//! Manage saved manual requests without changing automatic checks.
use super::{Session, Summary, text};
use crate::placement::Allowed;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{path::Path, time::Duration};
use uuid::Uuid;

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// Show the waiting request and the state of each chosen computer.
    Show,
    /// Queue one check of the current revision. It may start immediately.
    Add {
        /// Use check for a machine check or project to run repository tests.
        #[arg(value_parser=["check","project"])]
        kind: String,
        /// Allow local, paired, either or one exact ID from machines list.
        #[arg(long)]
        on: String,
    },
    /// Remove only this waiting request. Running builds are never stopped.
    Cancel { id: Uuid },
}

#[derive(Deserialize)]
struct Request {
    id: Uuid,
    scenario: String,
    requested: u64,
    sha: String,
    local: bool,
    worker: Option<Uuid>,
}

fn choose(state: &Summary, on: &str) -> Result<Allowed> {
    let allowed = state
        .allowed
        .context("Update the manager to check permissions.")?;
    let local = matches!(on, "local" | "either");
    ensure!(
        !local || (allowed.local && !state.manager_only),
        "Local checks are not allowed for this project."
    );
    let worker = if on == "local" {
        None
    } else {
        let id = allowed
            .worker
            .context("Allow a paired computer for this project first.")?;
        ensure!(
            matches!(on, "paired" | "either") || on == id.to_string(),
            "Choose local, paired, either or this project's allowed computer ID."
        );
        Some(id)
    };
    Ok(Allowed { local, worker })
}

fn describe(state: &Summary, item: &Request) -> Result<String> {
    let kind = match item.scenario.as_str() {
        "check" => "Machine check",
        "project" => "Project tests",
        _ => bail!("Unknown request. Check the dashboard."),
    };
    let revision: String = text(&item.sha).chars().take(8).collect();
    let mut lines = vec![
        format!(
            "{} · {kind} · {revision} · waiting {}s",
            text(&state.project),
            crate::now().saturating_sub(item.requested)
        ),
        format!("Request {}", item.id),
    ];
    if state.checks_disabled {
        lines.push("Checks are disabled for this project.".into());
    }
    if item.local {
        lines.push(format!("This computer · {}", state.computer("local", None)));
    }
    if let Some(id) = item.worker {
        let key = id.to_string();
        lines.push(match state.computers().iter().find(|w| w.id == key) {
            Some(worker) => format!(
                "{} · {}",
                text(&worker.name),
                state.computer(&key, Some(worker))
            ),
            None => format!("{id} · disconnected"),
        });
    }
    Ok(lines.join("\n"))
}

/// Run one queue action against the manager at root, scoped to the selected
/// project. Return errors on ambiguity, rejected choices or uncertain delivery.
pub(crate) async fn run(root: &Path, selected: Option<&str>, action: Action) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    ensure!(
        selected.is_some() || state.projects.len() == 1,
        "Choose a project with --selected owner/project before using queue."
    );
    let current = state
        .waiting
        .clone()
        .map(serde_json::from_value::<Request>)
        .transpose()?;
    let (path, body) = match action {
        Action::Show => {
            if let Some(item) = current {
                println!("{}", describe(&state, &item)?);
            } else {
                println!("{} · No manual request waiting.", text(&state.project));
            }
            return Ok(());
        }
        Action::Add { kind, on } => {
            ensure!(
                current.is_none(),
                "A request is already waiting. Use queue show."
            );
            (format!("waiting/{kind}"), Some(choose(&state, &on)?))
        }
        Action::Cancel { id } => {
            ensure!(
                current.is_some_and(|r| r.id == id),
                "This request is no longer waiting. Check queue show and status --live."
            );
            (format!("waiting/{id}/cancel"), None)
        }
    };
    let mut request = session
        .request(reqwest::Method::POST, &path)
        .query(&[("project", &state.project)])
        .timeout(Duration::from_secs(90));
    if let Some(value) = body {
        request = request.json(&value);
    }
    let response = request
        .send()
        .await
        .context("Delivery uncertain. Check queue show and status --live before retrying.")?;
    if response.status() == reqwest::StatusCode::CONFLICT {
        bail!(
            "Request refused. {}",
            text(&response.text().await.unwrap_or_default())
        );
    }
    ensure!(
        response.status().is_success(),
        "Check queue show and status --live before retrying."
    );
    if let Some(choice) = body {
        let item: Request = response
            .json()
            .await
            .context("Cannot verify request. Check queue show and status --live.")?;
        ensure!(
            item.local == choice.local && item.worker == choice.worker,
            "Unexpected computer choice. Check the dashboard."
        );
        println!(
            "{} · Request {} accepted. It may start immediately.",
            text(&state.project),
            item.id
        );
    } else {
        println!("{} · Waiting request cancelled.", text(&state.project));
    }
    Ok(())
}
