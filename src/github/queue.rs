//! Poll queued GitHub Actions jobs for an enabled repository and match
//! unassigned jobs whose `runs-on` labels request GitterUp.
use super::Github;
use crate::{
    Job,
    link::{Architecture, GuestOs},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

/// Runner label for normal/PR jobs routed to GitterUp.
pub(crate) const CHECK_LABEL: &str = "gitterup";
/// Runner label for privileged/deployment jobs routed to GitterUp.
pub(crate) const DEPLOY_LABEL: &str = "gitterup-deploy";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ticket {
    pub(crate) run: u64,
    pub(crate) job: u64,
    pub(crate) label: String,
    pub(crate) os: GuestOs,
    pub(crate) arch: Option<Architecture>,
    pub(crate) branch: String,
    pub(crate) sha: String,
    pub(crate) workflow_name: String,
    pub(crate) job_name: String,
}

pub(crate) enum Lookup {
    Ready(Ticket),
    #[allow(dead_code)]
    Review { run: u64, reason: &'static str },
    Empty,
}

fn same_repo_run(run: &Value, repo: u64) -> bool {
    run["repository"]["id"] == repo
        && run["head_repository"]["id"] == repo
        && run["head_sha"].as_str().is_some_and(|s| !s.is_empty())
}

// GitHub can change an unassigned job from null to zero while it waits.
// Require an explicit ID field and reject contradictory runner details.
fn unassigned(job: &Value) -> bool {
    let empty_name = job
        .get("runner_name")
        .is_none_or(|v| v.is_null() || v == "");
    let empty_group = job
        .get("runner_group_id")
        .is_none_or(|v| v.is_null() || v == 0);
    empty_name
        && empty_group
        && match job.get("runner_id") {
            Some(Value::Null) => true,
            Some(id) if id == 0 => job["runner_name"] == "",
            _ => false,
        }
}

/// Parse the GitterUp runner class, guest OS, and optional architecture requested
/// by a job's `runs-on` labels. Requires `self-hosted`, exactly one supported OS
/// (`Linux`, `Windows`, or `macOS`), at most one processor architecture (`ARM64` or `X64`),
/// and either `gitterup` or `gitterup-deploy` (never both). No I/O or errors.
pub(crate) fn requested_target(
    labels: &[Value],
) -> Option<(&'static str, GuestOs, Option<Architecture>)> {
    let has = |wanted: &str| {
        labels
            .iter()
            .any(|l| l.as_str().is_some_and(|s| s.eq_ignore_ascii_case(wanted)))
    };
    if !has("self-hosted") {
        return None;
    }
    let os = match (has("Linux"), has("Windows"), has("macOS")) {
        (true, false, false) => GuestOs::Linux,
        (false, true, false) => GuestOs::Windows,
        (false, false, true) => GuestOs::Macos,
        _ => return None,
    };
    let arch = match (has("ARM64"), has("X64")) {
        (true, false) => Some(Architecture::Arm64),
        (false, true) => Some(Architecture::X64),
        (false, false) => None,
        (true, true) => return None,
    };
    let check = has(CHECK_LABEL);
    let deploy = has(DEPLOY_LABEL);
    let label = match (check, deploy) {
        (true, false) => CHECK_LABEL,
        (false, true) => DEPLOY_LABEL,
        _ => return None,
    };
    Some((label, os, arch))
}

fn waiting_jobs(
    reply: &Value,
    run: u64,
    branch: &str,
    sha: &str,
    workflow_name: &str,
) -> Vec<Ticket> {
    let Some(jobs) = reply["jobs"].as_array() else {
        return Vec::new();
    };
    let mut tickets = Vec::new();
    for job in jobs {
        let Some(job_id) = job["id"].as_u64() else {
            continue;
        };
        let Some(labels) = job["labels"].as_array() else {
            continue;
        };
        let Some((label, os, arch)) = requested_target(labels) else {
            continue;
        };
        if job["run_id"] != run || job["status"] != "queued" || !unassigned(job) {
            continue;
        }
        let job_branch = job["head_branch"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(branch);
        let job_sha = job["head_sha"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(sha);
        let job_name = job["name"].as_str().unwrap_or_default().trim();
        tickets.push(Ticket {
            run,
            job: job_id,
            label: label.to_owned(),
            os,
            arch,
            branch: job_branch.to_owned(),
            sha: job_sha.to_owned(),
            workflow_name: workflow_name.trim().to_owned(),
            job_name: job_name.to_owned(),
        });
    }
    tickets.sort_unstable_by_key(|t| t.job);
    tickets
}

impl Github {
    /// Find the oldest unassigned queued GitterUp job for this repository across
    /// queued and in-progress runs that passes `eligible` (unclaimed and runnable
    /// by a free matching computer). Reject fork pull requests (`head_repository.id != repo`).
    /// Propagate API and eligibility errors.
    pub(crate) async fn queued(
        &self,
        repo: u64,
        eligible: impl Fn(&Ticket) -> Result<bool>,
    ) -> Result<Lookup> {
        let mut runs: Vec<(u64, String, String, String)> = Vec::new();
        for status in ["queued", "in_progress"] {
            let response = self
                .get(&format!("/actions/runs?status={status}&per_page=50&page=1"))
                .await?;
            let rows = response["workflow_runs"]
                .as_array()
                .context("Missing workflow runs")?;
            for run in rows {
                if !same_repo_run(run, repo) {
                    continue;
                }
                let Some(id) = run["id"].as_u64() else {
                    continue;
                };
                let sha = run["head_sha"].as_str().unwrap_or_default().to_owned();
                let branch = run["head_branch"].as_str().unwrap_or_default().to_owned();
                let workflow_name = run["name"].as_str().unwrap_or_default().to_owned();
                runs.push((id, branch, sha, workflow_name));
            }
        }
        runs.sort_unstable_by_key(|(id, _, _, _)| *id);
        runs.dedup_by_key(|(id, _, _, _)| *id);

        for (run, branch, sha, workflow_name) in runs {
            let jobs = self
                .get(&format!("/actions/runs/{run}/jobs?per_page=100"))
                .await?;
            for ticket in waiting_jobs(&jobs, run, &branch, &sha, &workflow_name) {
                if eligible(&ticket)? {
                    return Ok(Lookup::Ready(ticket));
                }
            }
        }
        Ok(Lookup::Empty)
    }

    /// Recheck the queued job before preparing a guest or issuing its registration.
    /// Fail if another runner took it, the run ended, or its platform/label/repository changed.
    pub(crate) async fn verify_waiting(&self, job: &Job) -> Result<()> {
        let id = job.run_id.context("Missing queue ID")?;
        let target_job = job.queued_job.context("Missing queued job ID")?;
        let expected_label = job
            .queued_label
            .as_deref()
            .unwrap_or(CHECK_LABEL);
        let run = self.run(job).await?.context("Run disappeared")?;
        ensure!(
            run["status"] == "queued" || run["status"] == "in_progress",
            "The requested build is no longer waiting"
        );
        let jobs = self
            .get(&format!("/actions/runs/{id}/jobs?per_page=100"))
            .await?;
        let branch = job.branch.as_deref().unwrap_or_default();
        let workflow_name = run["name"].as_str().unwrap_or_default();
        let found = waiting_jobs(&jobs, id, branch, &job.sha, workflow_name)
            .into_iter()
            .find(|t| t.job == target_job);
        ensure!(
            found.is_some_and(|t| {
                t.label == expected_label
                    && t.os == job.os
                    && t.arch.is_none_or(|wanted| wanted == job.arch)
            }),
            "The waiting job changed"
        );
        Ok(())
    }
}

/// Match a previously accepted queue item across status changes. Reject forks and missing data.
pub(super) fn matches(job: &Job, run: &Value) -> bool {
    let (Some(repo), Some(id)) = (job.repo_id, job.run_id) else {
        return false;
    };
    run["id"] == id && same_repo_run(run, repo) && run["head_sha"] == job.sha
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_explicitly_unassigned_jobs_are_eligible() {
        assert!(unassigned(&json!({"runner_id":null})));
        assert!(unassigned(
            &json!({"runner_id":0,"runner_name":"","runner_group_id":0})
        ));
        for value in [
            json!({}),
            json!({"runner_id":0}),
            json!({"runner_id":0,"runner_name":"assigned"}),
            json!({"runner_id":null,"runner_name":"assigned"}),
            json!({"runner_id":0,"runner_name":"","runner_group_id":1}),
            json!({"runner_id":"0","runner_name":""}),
        ] {
            assert!(!unassigned(&value));
        }
    }

    #[test]
    fn fork_runs_and_mixed_runner_labels_are_rejected() {
        let same_repo = json!({
            "id": 42,
            "event": "pull_request",
            "head_branch": "feature/test",
            "head_sha": "abc123",
            "repository": {"id": 5},
            "head_repository": {"id": 5}
        });
        assert!(same_repo_run(&same_repo, 5));
        assert!(!same_repo_run(&same_repo, 6));

        let mut fork = same_repo.clone();
        fork["head_repository"]["id"] = json!(99);
        assert!(!same_repo_run(&fork, 5));

        let jobs = json!({
            "total_count": 7,
            "jobs": [
                {"id": 10, "name": "Check", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "feature/test", "labels": ["self-hosted", "Linux", "gitterup"]},
                {"id": 11, "name": "Deploy", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "main", "labels": ["self-hosted", "Linux", "ARM64", "gitterup-deploy"]},
                {"id": 12, "name": "Mixed", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "main", "labels": ["self-hosted", "Linux", "gitterup", "gitterup-deploy"]},
                {"id": 13, "name": "WinBuild", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "feature/test", "labels": ["self-hosted", "Windows", "X64", "gitterup"]},
                {"id": 14, "name": "BothOs", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "main", "labels": ["self-hosted", "Linux", "Windows", "X64", "gitterup"]},
                {"id": 15, "name": "MacBuild", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "main", "labels": ["self-hosted", "macOS", "ARM64", "gitterup"]},
                {"id": 16, "name": "LinuxMac", "run_id": 42, "status": "queued", "runner_id": null, "head_sha": "abc123", "head_branch": "main", "labels": ["self-hosted", "Linux", "macOS", "ARM64", "gitterup"]}
            ]
        });
        let found = waiting_jobs(&jobs, 42, "feature/test", "abc123", "Deploy");
        assert_eq!(found.len(), 4);
        assert_eq!(found[0].job, 10);
        assert_eq!(found[0].label, CHECK_LABEL);
        assert_eq!(found[0].os, GuestOs::Linux);
        assert_eq!(found[0].arch, None);
        assert_eq!(found[0].workflow_name, "Deploy");
        assert_eq!(found[0].job_name, "Check");
        assert_eq!(found[1].job, 11);
        assert_eq!(found[1].label, DEPLOY_LABEL);
        assert_eq!(found[1].os, GuestOs::Linux);
        assert_eq!(found[1].arch, Some(Architecture::Arm64));
        assert_eq!(found[1].job_name, "Deploy");
        assert_eq!(found[2].job, 13);
        assert_eq!(found[2].label, CHECK_LABEL);
        assert_eq!(found[2].os, GuestOs::Windows);
        assert_eq!(found[2].arch, Some(Architecture::X64));
        assert_eq!(found[2].job_name, "WinBuild");
        assert_eq!(found[3].job, 15);
        assert_eq!(found[3].label, CHECK_LABEL);
        assert_eq!(found[3].os, GuestOs::Macos);
        assert_eq!(found[3].arch, Some(Architecture::Arm64));
        assert_eq!(found[3].job_name, "MacBuild");
    }
}
