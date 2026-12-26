//! Inspect and pause build computers through the local manager.
use super::{Session, Summary, text};
use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// Show computer IDs and availability for the selected project.
    List,
    /// Pause new work across all projects and wait for cleanup. Leave paused on timeout.
    Drain {
        /// Use local or the exact paired ID from machines list.
        id: String,
        /// Seconds to wait after pausing. Zero checks once.
        #[arg(long, default_value_t = 300)]
        timeout: u32,
    },
    /// Let all authorized projects use this computer again. Waiting work may start.
    Resume { id: String },
}

// The status already includes free space when a check cannot fit.
fn storage(free: Option<u64>) -> String {
    use crate::machine::{IMAGE_GIB, RUN_GIB};
    match free {
        None => String::new(),
        Some(0) => " · check the build drive (full or unreadable)".into(),
        Some(n) if n < RUN_GIB => format!(" · free {} more GiB for checks", RUN_GIB - n),
        Some(n) if n < IMAGE_GIB => format!(
            " · {n} GiB free · free {} more GiB to refresh the image",
            IMAGE_GIB - n
        ),
        Some(n) => format!(" · {n} GiB free"),
    }
}

impl Summary {
    // Return the manager inventory or the single worker from a previous version.
    pub(super) fn computers(&self) -> &[super::Worker] {
        self.workers.as_deref().unwrap_or(self.worker.as_slice())
    }

    fn label(&self, id: &str) -> Result<String> {
        if id == "local" && !self.manager_only {
            return Ok("This computer".into());
        }
        let worker = self
            .computers()
            .iter()
            .find(|w| w.id == id && uuid::Uuid::parse_str(id).is_ok())
            .context("Unknown computer. Use the exact ID from machines list.")?;
        Ok(text(&worker.name))
    }

    fn drained(&self, id: &str) -> Result<bool> {
        self.label(id)?;
        ensure!(
            self.paused.iter().any(|p| p == id),
            "The computer is no longer paused. Check machines list."
        );
        let reserved = self
            .reserved
            .as_ref()
            .context("Update the manager to verify active work.")?;
        if reserved.iter().any(|r| r == id) || self.occupancy.contains_key(id) {
            return Ok(false);
        }
        if id == "local" {
            return Ok(true);
        }
        Ok(self
            .computers()
            .iter()
            .find(|w| w.id == id)
            .is_some_and(|w| w.online && w.capacity.as_ref().is_some_and(|c| !c.busy)))
    }
}

/// Run a machine command using the private session in root. The optional selected
/// project scopes the availability display. Return errors on missing computers,
/// manager changes, failed updates or unverified cleanup.
pub(crate) async fn run(root: &Path, selected: Option<&str>, action: Action) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    let (id, timeout) = match action {
        Action::List => {
            println!("{} · pausing affects all projects", text(&state.project));
            if !state.manager_only {
                println!(
                    "local · This computer · {}{}",
                    state.computer("local", None),
                    storage(state.local_capacity.as_ref().map(|c| c.free_gib))
                );
            }
            for w in state.computers() {
                println!(
                    "{} · {} · {}{}",
                    text(&w.id),
                    text(&w.name),
                    state.computer(&w.id, Some(w)),
                    storage(w.capacity.as_ref().filter(|_| w.online).map(|c| c.free_gib))
                );
            }
            if state.computers().is_empty() && state.manager_only {
                println!("No build computers connected.")
            }
            return Ok(());
        }
        Action::Drain { id, timeout } => (id, Some(timeout)),
        Action::Resume { id } => (id, None),
    };
    let name = state.label(&id)?;
    if timeout.is_some() {
        ensure!(
            state.reserved.is_some(),
            "Update the manager before draining."
        )
    }
    let verb = if timeout.is_some() { "pause" } else { "resume" };
    let response = session
        .request(reqwest::Method::POST, &format!("computers/{id}/{verb}"))
        .query(&[("project", &state.project)])
        .send()
        .await
        .context("Could not confirm the change. Check machines list.")?;
    ensure!(
        response.status() == reqwest::StatusCode::NO_CONTENT,
        "Manager rejected the change. Check machines list."
    );
    let Some(seconds) = timeout else {
        println!("{name} · resumed for all authorized projects");
        return Ok(());
    };
    println!("{name} · paused for all projects · waiting for work and cleanup");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds.into());
    loop {
        let current = session
            .read(Some(&state.project))
            .await
            .context("Pause requested. Could not verify cleanup. Check machines list.")?;
        if current.drained(&id)? {
            println!("{name} · drained and paused");
            return Ok(());
        }
        let now = tokio::time::Instant::now();
        ensure!(
            now < deadline,
            "Still paused. Work, cleanup or reconnection is pending. Check machines list before maintenance."
        );
        tokio::time::sleep_until(deadline.min(now + Duration::from_secs(1))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn drain_requires_pause_and_a_clean_online_computer() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut s:Summary=serde_json::from_value(json!({
            "project":"example/site","projects":["example/site"],"managerOnly":false,
            "checksDisabled":false,"occupancy":{},"reserved":[],"paused":[id,"local"],
            "worker":{"id":id,"name":"Example","online":true,"capacity":{"cores":4,"free_gib":20,"busy":false}},
            "jobs":[],"recovering":[]
        })).unwrap();
        assert!(s.drained(&id).unwrap());
        assert!(s.drained("local").unwrap());
        s.reserved = Some(vec![id.clone()]);
        assert!(!s.drained(&id).unwrap());
        s.reserved = Some(vec![]);
        s.occupancy.insert(id.clone(), "other/site".into());
        assert!(!s.drained(&id).unwrap());
        assert!(s.drained("local").unwrap());
        s.occupancy.clear();
        s.worker.as_mut().unwrap().online = false;
        assert!(!s.drained(&id).unwrap());
        s.worker.as_mut().unwrap().online = true;
        s.worker.as_mut().unwrap().capacity.as_mut().unwrap().busy = true;
        assert!(!s.drained(&id).unwrap());
        s.worker.as_mut().unwrap().capacity = None;
        assert!(!s.drained(&id).unwrap());
        s.worker = None;
        assert!(s.drained(&id).is_err());
        s.paused.clear();
        assert!(s.drained("local").is_err());
        s.manager_only = true;
        assert!(s.label("local").is_err());
    }
}

#[test]
fn disk_advice_prioritizes_checks_before_maintenance() {
    assert!(storage(None).is_empty());
    assert!(storage(Some(0)).contains("unreadable"));
    assert!(storage(Some(14)).contains("1 more GiB for checks"));
    assert!(storage(Some(15)).contains("9 more GiB to refresh"));
    assert!(storage(Some(23)).contains("1 more GiB to refresh"));
    assert_eq!(storage(Some(24)), " · 24 GiB free");
}
