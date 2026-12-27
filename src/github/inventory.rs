//! Read-only workflow inventory for routing compatible Linux, macOS, and Windows jobs to GitterUp.
use super::{Github, Scenario, queue, workflow};
use crate::link::GuestOs;
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
pub(crate) struct Report {
    pub(crate) revision: String,
    pub(crate) jobs: Vec<Entry>,
    pub(crate) remaining: usize,
    pub(crate) migration: super::migration::Plan,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) file: String,
    pub(crate) job: String,
    pub(crate) route: String,
    pub(crate) state: String,
    pub(crate) reasons: Vec<String>,
}

/// Planned `runs-on` change for one routable workflow job.
pub(super) struct RoutableJob {
    pub(super) job: String,
    pub(super) current_route: String,
    pub(super) os: GuestOs,
    pub(super) label: &'static str,
}

impl RoutableJob {
    /// Format the YAML flow sequence written into `runs-on` for this job.
    pub(super) fn target_runs_on(&self) -> String {
        match self.os {
            GuestOs::Linux => format!("[self-hosted, Linux, {}]", self.label),
            GuestOs::Windows => format!("[self-hosted, Windows, X64, {}]", self.label),
            GuestOs::Macos => format!("[self-hosted, macOS, ARM64, {}]", self.label),
        }
    }
}

fn unknown(file: &str, reason: &str) -> Entry {
    Entry {
        file: file.into(),
        job: "Whole file".into(),
        route: "Unknown".into(),
        state: "Unknown".into(),
        reasons: vec![reason.into()],
    }
}

fn route(value: &Value) -> String {
    let values = match value.as_array() {
        Some(labels) => labels.as_slice(),
        None => std::slice::from_ref(value),
    };
    let mut out = Vec::new();
    for label in values {
        let Some(s) = label.as_str() else {
            return "Unknown".into();
        };
        if s.contains("${{") {
            return "Chosen at run time".into();
        }
        if s.is_empty()
            || s.len() > 64
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return "Unknown".into();
        }
        out.push(s);
    }
    if out.is_empty() || out.len() > 8 {
        return "Unknown".into();
    }
    out.join(", ")
}

fn has_gitterup_label(route: &str) -> bool {
    route.split(", ").any(|token| {
        token.eq_ignore_ascii_case(queue::CHECK_LABEL)
            || token.eq_ignore_ascii_case(queue::DEPLOY_LABEL)
    })
}

/// Choose the isolated GitterUp runner label for a routable job.
/// Jobs using a deployment environment, OIDC `id-token` permissions, or a
/// deployment job name use the separate deploy runner class. No I/O or errors.
pub(super) fn target_label(job_name: &str, job: &Value) -> &'static str {
    let lower = job_name.to_ascii_lowercase();
    let privileged_name = ["deploy", "apply", "release", "publish"]
        .iter()
        .any(|word| lower.contains(word));
    if job.get("environment").is_some()
        || job["permissions"].get("id-token").is_some()
        || privileged_name
    {
        queue::DEPLOY_LABEL
    } else {
        queue::CHECK_LABEL
    }
}

fn classify_job(file: &str, name: &str, job: &Value, exact: bool) -> (Entry, Option<RoutableJob>) {
    let mut entry = Entry {
        file: file.into(),
        job: name.chars().take(100).collect(),
        route: route(&job["runs-on"]),
        state: "Compatible".into(),
        reasons: vec![],
    };
    if exact {
        entry.route = "GitterUp · temporary Linux computer".into();
        return (entry, None);
    }
    let labels = entry.route.to_ascii_lowercase();
    let mut unsupported = false;
    let mut target_os = GuestOs::Linux;
    if job.get("uses").is_some() {
        entry
            .reasons
            .push("Calls another workflow. Review it separately.".into());
        entry.state = "Unknown".into();
    } else if labels == "chosen at run time" || labels == "unknown" {
        entry.state = "Unknown".into();
        entry
            .reasons
            .push("The computer cannot be determined in advance.".into());
    } else if labels.starts_with("macos-") || labels.contains("macos") {
        target_os = GuestOs::Macos;
    } else if labels.starts_with("windows-") || labels.contains("windows") {
        target_os = GuestOs::Windows;
    } else if !labels.starts_with("ubuntu-") && !labels.contains("linux") {
        entry.state = "Unknown".into();
        entry
            .reasons
            .push("Review the computer requirements.".into());
    }
    if job.get("container").is_some() || job.get("services").is_some() {
        unsupported = true;
        entry.reasons.push("Requires container support.".into());
    }
    if unsupported {
        entry.state = "Unsupported".into();
    }
    if entry.state != "Compatible" {
        return (entry, None);
    }
    if has_gitterup_label(&entry.route) {
        entry.reasons.push("Already routed to GitterUp.".into());
        return (entry, None);
    }
    let label = target_label(name, job);
    let routable = RoutableJob {
        job: name.to_owned(),
        current_route: entry.route.clone(),
        os: target_os,
        label,
    };
    entry.reasons.push(format!(
        "Route to {} (preserves triggers, steps, permissions and check names).",
        routable.target_runs_on()
    ));
    (entry, Some(routable))
}

/// Return all Linux and Windows jobs in a workflow file that can be routed by
/// updating only `runs-on`. Skips bundled GitterUp starter files, jobs
/// already targeting GitterUp, and unreadable or unsupported jobs. No errors.
pub(super) fn routable_jobs(file: &str, source: &str) -> Vec<RoutableJob> {
    if file == super::WORKFLOW || file == workflow(Scenario::Project).0 {
        return Vec::new();
    }
    let Ok(doc) = serde_saphyr::from_str::<Value>(source) else {
        return Vec::new();
    };
    let Some(jobs) = doc["jobs"]
        .as_object()
        .filter(|j| !j.is_empty() && j.len() <= 256)
    else {
        return Vec::new();
    };
    jobs.iter()
        .filter_map(|(name, job)| classify_job(file, name, job, false).1)
        .collect()
}

fn inspect(file: &str, source: &str) -> Vec<Entry> {
    let Ok(doc) = serde_saphyr::from_str::<Value>(source) else {
        return vec![unknown(
            file,
            "Could not read this workflow. Review its YAML on GitHub.",
        )];
    };
    let Some(jobs) = doc["jobs"]
        .as_object()
        .filter(|j| !j.is_empty() && j.len() <= 256)
    else {
        return vec![unknown(file, "No readable job list or too many jobs.")];
    };
    let exact = [Scenario::Check, Scenario::Project]
        .into_iter()
        .any(|s| workflow(s).0 == file && super::supported(s, source));
    jobs.iter()
        .map(|(name, job)| classify_job(file, name, job, exact).0)
        .collect()
}

impl Github {
    /// Inspect the connected private project's default commit without executing it.
    /// Return job classifications and an omitted file count. Propagate identity,
    /// directory and access errors. Mark unreadable individual files as unknown.
    pub(crate) async fn inventory(&self) -> Result<Report> {
        let (_, revision, _) = self.private_head(None).await?;
        let dir = "/contents/.github/workflows";
        let listing = self.get(&format!("{dir}?ref={revision}")).await?;
        let entries = listing.as_array().context("Missing workflow list")?;
        ensure!(entries.len() < 1000, "Workflow list may be incomplete");
        let mut files = entries
            .iter()
            .filter_map(|e| Some((e["name"].as_str()?, e)))
            .filter(|(name, _)| name.ends_with(".yml") || name.ends_with(".yaml"))
            .collect::<Vec<_>>();
        files.sort_by_key(|(name, _)| *name);
        let remaining = files.len().saturating_sub(40);
        let mut jobs = Vec::new();
        let mut sources = std::collections::HashMap::new();
        for (file, item) in files.into_iter().take(40) {
            if item["type"] != "file"
                || !item["size"].as_u64().is_some_and(|size| size <= 128 * 1024)
                || file.contains('/')
                || file.chars().any(char::is_control)
            {
                jobs.push(unknown(file, "Not a regular workflow file under 128 KiB."));
                continue;
            }
            let mut path = reqwest::Url::parse(&self.base)?;
            path.set_path("/");
            path.path_segments_mut().unwrap().push(file);
            let encoded = path.path();
            let contents = self
                .request(
                    Method::GET,
                    &format!("{dir}{encoded}?ref={revision}"),
                    None,
                    true,
                )
                .await?;
            if let Some(source) = contents.as_str().filter(|s| s.len() <= 128 * 1024) {
                jobs.extend(inspect(file, source));
                sources.insert(file.to_owned(), source.to_owned());
            } else {
                jobs.push(unknown(file, "This workflow could not be read."))
            }
        }
        Ok(Report {
            revision,
            jobs,
            remaining,
            migration: super::migration::plan(entries, &sources, remaining),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_and_windows_jobs_with_credentials_or_environments_are_routable() {
        let entries = inspect(
            "deploy.yml",
            r#"jobs:
  check:
    runs-on: ubuntu-24.04
    steps: [{run: "npm test"}]
  deploy:
    runs-on: ubuntu-24.04
    environment: production
    permissions:
      id-token: write
    steps: [{run: "node deploy.mjs"}]
  routed:
    runs-on: [self-hosted, Linux, gitterup]
    steps: [{run: "echo ok"}]
  containerized:
    runs-on: ubuntu-latest
    container: node:24
    steps: [{run: "npm test"}]
  call:
    uses: example/shared/.github/workflows/ci.yml@main
  windows:
    runs-on: windows-latest
    steps: [{run: "cargo test"}]
  mac:
    runs-on: macos-latest
  matrix:
    strategy: {matrix: {os: [ubuntu-latest]}}
    runs-on: ${{ matrix.os }}
  keys:
    runs-on: ubuntu-latest
    env: {TOKEN: "${{ secrets.private-data }}"}
"#,
        );
        assert_eq!(entries.len(), 9);
        for (name, expected) in [
            ("check", "Compatible"),
            ("deploy", "Compatible"),
            ("routed", "Compatible"),
            ("windows", "Compatible"),
            ("mac", "Compatible"),
            ("keys", "Compatible"),
            ("containerized", "Unsupported"),
            ("call", "Unknown"),
            ("matrix", "Unknown"),
        ] {
            assert_eq!(
                entries.iter().find(|e| e.job == name).unwrap().state,
                expected,
                "unexpected state for {name}"
            );
        }
        let report = serde_json::to_string(&entries).unwrap();
        assert!(!report.contains("private-data") && !report.contains("npm test"));
        assert!(
            entries
                .iter()
                .find(|e| e.job == "deploy")
                .unwrap()
                .reasons[0]
                .contains("gitterup-deploy")
        );
        assert!(
            entries
                .iter()
                .find(|e| e.job == "check")
                .unwrap()
                .reasons[0]
                .contains("[self-hosted, Linux, gitterup]")
        );
        assert!(
            entries
                .iter()
                .find(|e| e.job == "windows")
                .unwrap()
                .reasons[0]
                .contains("[self-hosted, Windows, X64, gitterup]")
        );
        assert!(
            entries
                .iter()
                .find(|e| e.job == "mac")
                .unwrap()
                .reasons[0]
                .contains("[self-hosted, macOS, ARM64, gitterup]")
        );
        for source in ["invalid: [", "jobs: {}", "jobs: {build: {}, build: {}}"] {
            assert_eq!(inspect("other.yml", source)[0].state, "Unknown")
        }
    }
}
