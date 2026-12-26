//! Read connected projects and workflow compatibility through the manager.
use super::{Session, text};
use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// List connected projects.
    List,
    /// Load a saved organization into the running Compose manager.
    LoadOrganization { name: String },
    /// Check GitHub reads for all connected projects or just --selected. Starts no builds.
    Verify,
    /// Read existing workflows on the default branch. No builds or edits.
    Inspect,
    /// Preview migration without changing files. Export a patch only for an exact revision.
    Migrate {
        /// Print only the selected patch to standard output.
        #[arg(long, value_enum, requires = "revision")]
        patch: Option<Direction>,
        /// Full commit shown in the preview. Prevent exporting after the project changes.
        #[arg(long, requires = "patch")]
        revision: Option<String>,
    },
}
#[derive(Clone, clap::ValueEnum)]
pub(crate) enum Direction {
    Forward,
    Rollback,
}

/// List projects or inspect the selected project through the session under root.
/// Return an error on an ambiguous selection, unavailable manager or failed read.
pub(crate) async fn run(root: &Path, selected: Option<&str>, action: Action) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    if let Action::LoadOrganization { name } = action {
        ensure!(
            crate::organizations::valid(&name),
            "Enter just the GitHub organization name."
        );
        let response = session
            .request(reqwest::Method::POST, &format!("organizations/{name}/load"))
            .query(&[("project", &state.project)])
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        ensure!(
            response.status() == reqwest::StatusCode::NO_CONTENT,
            "Could not load the organization. Check setup and the manager version."
        );
        println!("Organization connected. Review project permissions in the dashboard.");
        return Ok(());
    }
    if matches!(action, Action::Verify) {
        ensure!(
            !state.projects.is_empty()
                && selected.is_none_or(|s| state.projects.iter().any(|p| p == s)),
            "Incomplete project list. Check the manager version."
        );
        let mut failed = 0;
        for project in state
            .projects
            .iter()
            .filter(|p| selected.is_none_or(|name| name == p.as_str()))
        {
            let response = session
                .request(reqwest::Method::POST, "projects/verify")
                .query(&[("project", project)])
                .timeout(Duration::from_secs(120))
                .send()
                .await;
            let message = match response {
                Ok(r) if r.status() == reqwest::StatusCode::NO_CONTENT => {
                    println!("{} · Project and runner list readable", text(project));
                    continue;
                }
                Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
                    text(&r.text().await.unwrap_or_default())
                }
                _ => "Could not confirm access. Check the manager connection and version.".into(),
            };
            failed += 1;
            println!("{} · {message}", text(project));
        }
        ensure!(
            failed == 0,
            "Could not verify GitHub access for {failed} of the selected projects."
        );
        return Ok(());
    }
    if matches!(action, Action::List) {
        for name in state.projects {
            println!("{}", text(&name))
        }
        return Ok(());
    }
    ensure!(
        state.projects.len() == 1 || selected.is_some(),
        "Choose a project with --selected owner/project before reviewing workflows."
    );
    let response = session
        .request(reqwest::Method::GET, "workflows")
        .query(&[("project", &state.project)])
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .context("Could not reach the manager for a workflow review.")?;
    ensure!(
        response.status().is_success(),
        "Could not read workflows. Check project access and the workflow folder."
    );
    let report: crate::github::inventory::Report = response
        .json()
        .await
        .context("Unexpected workflow report.")?;
    if let Action::Migrate { patch, revision } = action {
        let plan = report.migration;
        if let Some(direction) = patch {
            ensure!(
                revision.as_deref() == Some(report.revision.as_str()),
                "Revision changed. Review the project again."
            );
            ensure!(!plan.blocked, "Manual review required. No patch exported.");
            ensure!(
                !plan.forward.is_empty(),
                "Already current. No patch needed."
            );
            print!(
                "{}",
                match direction {
                    Direction::Forward => plan.forward,
                    Direction::Rollback => plan.rollback,
                }
            );
            return Ok(());
        }
        println!(
            "{} · {} · preview only",
            text(&state.project),
            text(&report.revision)
        );
        for step in plan.steps {
            println!("{}", text(&step))
        }
        if plan.blocked {
            println!("Manual review required. No patch generated.")
        } else if !plan.forward.is_empty() {
            println!(
                "Proposed changes\n{}\nRollback\n{}",
                plan.forward, plan.rollback
            )
        }
        return Ok(());
    }
    println!(
        "{} · {} · read only",
        text(&state.project),
        text(&report.revision).chars().take(8).collect::<String>()
    );
    if report.jobs.is_empty() {
        println!("No workflow jobs found.")
    }
    for entry in report.jobs {
        println!(
            "{} · {} / {} · {}",
            text(&entry.state),
            text(&entry.file),
            text(&entry.job),
            text(&entry.route)
        );
        for reason in entry.reasons {
            println!("  {}", text(&reason))
        }
    }
    if report.remaining > 0 {
        println!(
            "Partial review · {} more files left unchanged.",
            report.remaining
        )
    }
    Ok(())
}
