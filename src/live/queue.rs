//! Manage saved manual requests without changing automatic checks.
use super::{Session, Summary, text};
use crate::server::QueueChoice;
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
        /// Allow local, paired, either, available or one exact ID from machines list.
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
    #[serde(default)]
    extras: Vec<Uuid>,
}

fn choose(state: &Summary, on: &str) -> Result<QueueChoice> {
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
            matches!(on, "paired" | "either" | "available") || on == id.to_string(),
            "Choose local, paired, either, available or this project's allowed computer ID."
        );
        Some(id)
    };
    Ok(QueueChoice {
        local,
        worker,
        extras: if on == "available" {
            state.additional.clone()
        } else {
            vec![]
        },
    })
}

// A running job can release space during cleanup. Wait for its next report
// before suggesting an operator action on that computer.
fn next_step(
    state: &Summary,
    id: &str,
    name: &str,
    online: bool,
    report: Option<&super::Capacity>,
) -> Option<String> {
    if state.paused.iter().any(|key| key == id) {
        Some(format!("Resume {name} after maintenance"))
    } else if !online {
        Some(format!("Reconnect {name}"))
    } else if state.occupancy.contains_key(id)
        || state
            .reserved
            .as_ref()
            .is_some_and(|ids| ids.iter().any(|key| key == id))
    {
        None
    } else {
        report.filter(|info| !info.busy).and_then(|info| {
            if info.free_gib < crate::machine::RUN_GIB {
                Some(format!(
                    "Free {} more GiB on {name}",
                    crate::machine::RUN_GIB - info.free_gib
                ))
            } else if info.cores < 4 {
                Some("Choose a computer with four cores".into())
            } else {
                None
            }
        })
    }
}

impl Request {
    fn kind(&self) -> Result<&'static str> {
        match self.scenario.as_str() {
            "check" => Ok("Machine check"),
            "project" => Ok("Project tests"),
            _ => bail!("Unknown request. Check the dashboard."),
        }
    }

    fn age(&self, now: u64) -> String {
        match now.checked_sub(self.requested) {
            None => "waiting · check the manager clock".into(),
            Some(n @ 0..60) => format!("waiting {n}s"),
            Some(n @ 60..3600) => format!("waiting {}m {}s", n / 60, n % 60),
            Some(n) => format!("waiting {}h {}m", n / 3600, n / 60 % 60),
        }
    }

    // Keep normal work separate from problems that need an operator.
    // If either destination can make progress, do not ask for intervention.
    fn guidance(&self, state: &Summary) -> (Vec<String>, Option<String>) {
        let mut names = Vec::new();
        let mut actions = Vec::new();
        let mut progressing = false;
        let mut check = |id: &str, name: String, online: bool, report: Option<&super::Capacity>| {
            let action = next_step(state, id, &name, online, report);
            names.push(name);
            if let Some(action) = action {
                if !actions.contains(&action) {
                    actions.push(action);
                }
            } else {
                progressing = true;
            }
        };
        for id in self.worker.into_iter().chain(self.extras.iter().copied()) {
            let Some(w) = state.computers().iter().find(|w| w.id == id.to_string()) else {
                return (
                    vec![],
                    Some("Pairing changed. Cancel this request and choose again.".into()),
                );
            };
            check(&w.id, text(&w.name), w.online, w.capacity.as_ref());
        }
        if self.local && !state.manager_only {
            check(
                "local",
                "this computer".into(),
                true,
                state.local_capacity.as_ref(),
            );
        }
        let hint = if state.checks_disabled {
            Some("Checks are disabled for this project.".into())
        } else if names.is_empty() {
            Some("Review the computers for this request.".into())
        } else if progressing {
            None
        } else {
            if let Some(first) = actions.get_mut(1).and_then(|action| action.get_mut(..1)) {
                first.make_ascii_lowercase();
            }
            Some(format!("{}.", actions.join(" or ")))
        };
        (names, hint)
    }
}

/// Render a waiting request from a live snapshot at the given Unix time.
/// Fall back to a short notice for older responses. Never print request secrets.
pub(super) fn brief(state: &Summary, value: &serde_json::Value, now: u64) -> Vec<String> {
    let fallback = || vec!["Waiting request · see queue show".into()];
    let Ok(item) = Request::deserialize(value) else {
        return fallback();
    };
    let Ok(kind) = item.kind() else {
        return fallback();
    };
    let (names, hint) = item.guidance(state);
    let mut first = format!("{kind} · {}", item.age(now));
    if !names.is_empty() {
        first.push_str(&format!(" · {}", names.join(" or ")));
    }
    let mut lines = vec![first];
    lines.extend(hint);
    lines
}

fn describe(state: &Summary, item: &Request) -> Result<String> {
    let kind = item.kind()?;
    let revision: String = text(&item.sha).chars().take(8).collect();
    let mut lines = vec![
        format!(
            "{} · {kind} · {revision} · {}",
            text(&state.project),
            item.age(crate::now())
        ),
        format!("Request {}", item.id),
    ];
    lines.extend(item.guidance(state).1);
    if item.local {
        lines.push(format!("This computer · {}", state.computer("local", None)));
    }
    for id in item.worker.into_iter().chain(item.extras.iter().copied()) {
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
    if let Some(value) = &body {
        request = request.json(value);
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
            item.local == choice.local
                && item.worker == choice.worker
                && item.extras == choice.extras,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn available_queues_only_the_displayed_workers_and_reports_all_choices() {
        let primary = Uuid::new_v4();
        let second = Uuid::new_v4();
        let state:Summary=serde_json::from_value(json!({
            "project":"example/site","projects":["example/site"],"managerOnly":true,
            "checksDisabled":false,"occupancy":{},"paused":[],"jobs":[],"recovering":[],
            "allowed":{"local":false,"worker":primary},"additional":[second],
            "workers":[{"id":primary,"name":"First","online":false},{"id":second,"name":"Second","online":true}]
        })).unwrap();
        let choice = choose(&state, "available").unwrap();
        assert!(!choice.local);
        assert_eq!(choice.worker, Some(primary));
        assert_eq!(choice.extras, [second]);
        assert!(choose(&state, "paired").unwrap().extras.is_empty());
        let request = json!({"id":Uuid::new_v4(),"scenario":"project","requested":100,"sha":"abc","local":false,"worker":primary,"extras":[second]});
        assert_eq!(
            brief(&state, &request, 110),
            ["Project tests · waiting 10s · First or Second"]
        );
    }

    #[test]
    fn waiting_advice_only_when_all_choices_need_help() {
        let id = Uuid::new_v4();
        let mut request = json!({"id":Uuid::new_v4(),"scenario":"check","requested":100,"sha":"secret","local":true,"worker":id});
        let mut state: Summary = serde_json::from_value(json!({
            "project":"example/site","projects":["example/site"],"managerOnly":false,
            "checksDisabled":false,"occupancy":{},"paused":["local"],"jobs":[],"recovering":[],
            "workers":[{"id":id,"name":"Studio\n","online":false}],
            "localCapacity":{"cores":4,"free_gib":12,"busy":false}
        }))
        .unwrap();
        assert_eq!(
            brief(&state, &request, 170),
            [
                "Machine check · waiting 1m 10s · Studio or this computer",
                "Reconnect Studio or resume this computer after maintenance."
            ]
        );
        state.paused.clear();
        assert_eq!(
            brief(&state, &request, 3710)[0],
            "Machine check · waiting 1h 0m · Studio or this computer"
        );
        assert_eq!(
            brief(&state, &request, 170)[1],
            "Reconnect Studio or free 3 more GiB on this computer."
        );
        state.local_capacity.as_mut().unwrap().busy = true;
        assert_eq!(brief(&state, &request, 170).len(), 1);
        state.local_capacity.as_mut().unwrap().busy = false;
        state.reserved = Some(vec!["local".into()]);
        assert_eq!(brief(&state, &request, 170).len(), 1);
        state.reserved = None;
        state.local_capacity.as_mut().unwrap().free_gib = 20;
        assert_eq!(brief(&state, &request, 170).len(), 1);
        request["local"] = json!(false);
        assert_eq!(
            brief(&state, &request, 99),
            [
                "Machine check · waiting · check the manager clock · Studio",
                "Reconnect Studio."
            ]
        );
        state.workers.as_mut().unwrap()[0].online = true;
        assert_eq!(brief(&state, &request, 100).len(), 1);
        request["local"] = json!(true);
        state.workers = Some(vec![]);
        assert_eq!(
            brief(&state, &request, 101)[1],
            "Pairing changed. Cancel this request and choose again."
        );
    }
}
