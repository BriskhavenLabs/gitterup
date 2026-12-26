//! Read connected projects and workflow compatibility through the manager.
use super::{Session, text};
use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// List connected projects.
    List,
    /// Read existing workflows on the default branch. No builds or edits.
    Inspect,
}

/// List projects or inspect the selected project through the session under root.
/// Return an error on an ambiguous selection, unavailable manager or failed read.
pub(crate) async fn run(root: &Path, selected: Option<&str>, action: Action) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    if matches!(action, Action::List) {
        for name in state.projects {
            println!("{}", text(&name))
        }
        return Ok(());
    }
    ensure!(
        state.projects.len() == 1 || selected.is_some(),
        "Choose a project with --selected owner/project before repos inspect."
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
