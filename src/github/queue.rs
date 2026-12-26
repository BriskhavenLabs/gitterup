//! Adopt a manually requested project build only after matching its GitHub run
//! and single waiting job to the enabled project and verified default revision.
use super::{Github, workflow};
use crate::{Job, Scenario};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

const TITLE: &str = "GitterUp project check";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ticket {
    pub(crate) run: u64,
    pub(crate) job: u64,
}

pub(crate) enum Lookup {
    Ready(Ticket),
    Review { run: u64, reason: &'static str },
    Empty,
}

fn same_request(run: &Value, repo: u64, branch: &str) -> bool {
    let (file, _) = workflow(Scenario::Project);
    run["display_title"] == TITLE
        && run["event"] == "workflow_dispatch"
        && run["path"] == format!(".github/workflows/{file}")
        && run["head_branch"] == branch
        && run["repository"]["id"] == repo
        && run["head_repository"]["id"] == repo
}

fn eligible(run: &Value, repo: u64, branch: &str, sha: &str) -> bool {
    same_request(run, repo, branch) && run["run_attempt"] == 1 && run["head_sha"] == sha
}

// Report only a recognized request on the selected default branch. A title
// still being filled in by GitHub is neither eligible nor a reason to warn.
fn skipped(run: &Value, sha: &str) -> Option<&'static str> {
    let attempt = run["run_attempt"].as_u64()?;
    let head = run["head_sha"].as_str()?;
    if attempt > 1 {
        Some(
            "GitterUp skips reruns. Review the waiting run on GitHub and use Run workflow for a new request.",
        )
    } else if attempt == 1 && !head.is_empty() && head != sha {
        Some(
            "This request is for a different revision. Review it on GitHub and request a check of the latest code.",
        )
    } else {
        None
    }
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

fn waiting(reply: &Value, run: u64, branch: &str, sha: &str) -> Option<Ticket> {
    let [job] = reply["jobs"].as_array()?.as_slice() else {
        return None;
    };
    let labels = job["labels"].as_array()?;
    let label = format!("gitterup-{run}");
    if reply["total_count"] != 1
        || job["run_id"] != run
        || job["run_attempt"] != 1
        || job["head_sha"] != sha
        || job["head_branch"] != branch
        || job["name"] != "verify"
        || job["status"] != "queued"
        || !unassigned(job)
        || labels.len() != 3
        || !["self-hosted", "Linux", &label]
            .iter()
            .all(|wanted| labels.iter().any(|l| l == *wanted))
    {
        return None;
    }
    Some(Ticket {
        run,
        job: job["id"].as_u64()?,
    })
}

impl Github {
    /// Find the oldest eligible request for this repository, branch and revision.
    /// Skip IDs already claimed by this manager. If none can run, return the oldest
    /// unclaimed stale request or rerun for review. Propagate API, list and claim errors.
    pub(crate) async fn queued(
        &self,
        repo: u64,
        branch: &str,
        sha: &str,
        claimed: impl Fn(u64) -> Result<bool>,
    ) -> Result<Lookup> {
        let (file, _) = workflow(Scenario::Project);
        let mut runs = Vec::new();
        let mut review = Vec::new();
        for page in 1..=10 {
            let response=self.get(&format!("/actions/workflows/{file}/runs?event=workflow_dispatch&status=queued&per_page=100&page={page}")).await?;
            let rows = response["workflow_runs"]
                .as_array()
                .context("Missing workflow runs")?;
            for run in rows {
                if run["status"] != "queued" || !same_request(run, repo, branch) {
                    continue;
                }
                let id = run["id"].as_u64().context("Missing queued run ID")?;
                if eligible(run, repo, branch, sha) {
                    runs.push(id);
                } else if let Some(reason) = skipped(run, sha) {
                    review.push((id, reason));
                }
            }
            if rows.len() < 100 {
                break;
            }
        }
        runs.sort_unstable();
        runs.dedup();

        for run in runs {
            if claimed(run)? {
                continue;
            }
            let jobs = self.get(&format!("/actions/runs/{run}/jobs")).await?;
            if let Some(ticket) = waiting(&jobs, run, branch, sha) {
                return Ok(Lookup::Ready(ticket));
            }
        }
        review.sort_unstable();
        for (run, reason) in review {
            if !claimed(run)? {
                return Ok(Lookup::Review { run, reason });
            }
        }
        Ok(Lookup::Empty)
    }

    /// Recheck the queued job before preparing a guest or issuing its registration.
    /// Fail if another runner took it, it was rerun or its identity changed.
    pub(crate) async fn verify_waiting(&self, job: &Job) -> Result<()> {
        let id = job.run_id.context("Missing queue ID")?;
        let run = self.run(job).await?.context("Run disappeared")?;
        ensure!(
            run["status"] == "queued",
            "The requested build is no longer waiting"
        );
        let jobs = self.get(&format!("/actions/runs/{id}/jobs")).await?;
        let ticket = waiting(
            &jobs,
            id,
            job.branch.as_deref().context("Missing branch")?,
            &job.sha,
        );
        ensure!(
            ticket.is_some_and(|t| Some(t.job) == job.queued_job),
            "The waiting job changed"
        );
        Ok(())
    }
}

/// Match a previously accepted queue item across status changes. Missing data fails closed.
pub(super) fn matches(job: &Job, run: &Value) -> bool {
    let (Some(repo), Some(branch), Some(id)) = (job.repo_id, job.branch.as_deref(), job.run_id)
    else {
        return false;
    };
    run["id"] == id && eligible(run, repo, branch, &job.sha)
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
    fn matching_labels_cannot_grant_access() {
        let run = json!({"id":42,"display_title":TITLE,"event":"workflow_dispatch","path":".github/workflows/gitterup-project.yml","run_attempt":1,"head_branch":"main","head_sha":"abc","repository":{"id":5},"head_repository":{"id":5}});
        assert!(eligible(&run, 5, "main", "abc"));
        assert!(!eligible(&run, 6, "main", "abc"));
        for field in [
            "head_repository",
            "repository",
            "event",
            "path",
            "run_attempt",
            "head_sha",
            "head_branch",
            "display_title",
        ] {
            let mut changed = run.clone();
            changed[field] = Value::Null;
            assert!(!eligible(&changed, 5, "main", "abc"));
        }
        let jobs = json!({"total_count":1,"jobs":[{"name":"verify","run_id":42,"run_attempt":1,"id":10,"status":"queued","runner_id":null,"head_sha":"abc","head_branch":"main","labels":["self-hosted","Linux","gitterup-42"]}]});
        assert_eq!(
            waiting(&jobs, 42, "main", "abc"),
            Some(Ticket { run: 42, job: 10 })
        );
        for (key, value) in [
            ("name", json!("deploy")),
            (
                "labels",
                json!(["self-hosted", "Linux", "ARM64", "gitterup-42"]),
            ),
            ("status", json!("in_progress")),
            ("run_id", json!(50)),
            ("runner_id", json!(5)),
            ("run_attempt", json!(2)),
            ("labels", json!(["self-hosted", "Linux", "gitterup-43"])),
        ] {
            let mut changed = jobs.clone();
            changed["jobs"][0][key] = value;
            assert!(waiting(&changed, 42, "main", "abc").is_none())
        }
    }
}
