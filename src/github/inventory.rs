//! Read-only workflow inventory. Only byte-for-byte bundled checks can be dispatched.
use super::{Github, Scenario, workflow};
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
        .map(|(name, job)| {
            let mut entry = Entry {
                file: file.into(),
                job: name.chars().take(100).collect(),
                route: route(&job["runs-on"]),
                state: "Needs changes".into(),
                reasons: vec![],
            };
            if exact {
                entry.state = "Compatible".into();
                entry.route = "GitterUp · temporary Linux computer".into();
                return entry;
            }
            let labels = entry.route.to_ascii_lowercase();
            let details = job.to_string().to_ascii_lowercase();
            let mut unsupported = false;
            if job.get("uses").is_some() {
                entry
                    .reasons
                    .push("Calls another workflow. Review it separately.".into());
                entry.state = "Unknown".into();
            } else if labels == "chosen at run time" || labels == "unknown" {
                entry.state = "Unknown".into();
                entry
                    .reasons
                    .push("The computer cannot be determined in advance.".into())
            } else if labels.contains("macos") || labels.contains("windows") {
                unsupported = true;
                entry
                    .reasons
                    .push("This check needs a different operating system.".into())
            } else if !labels.starts_with("ubuntu-") && !labels.contains("linux") {
                entry.state = "Unknown".into();
                entry
                    .reasons
                    .push("Review the computer requirements.".into())
            }
            if !job["strategy"]["matrix"].is_null() {
                entry
                    .reasons
                    .push("Tests multiple combinations. Review each one.".into())
            }
            if job.get("environment").is_some() {
                unsupported = true;
                entry
                    .reasons
                    .push("Uses a deployment environment. Keep its protection rules.".into())
            }
            if job.get("container").is_some()
                || job.get("services").is_some()
                || details.contains("docker ")
            {
                unsupported = true;
                entry.reasons.push("Requires container support.".into())
            }
            if details.contains("sudo ") || details.contains("--privileged") {
                unsupported = true;
                entry
                    .reasons
                    .push("May require administrator access.".into())
            }
            if ["secrets.", "secrets[", "signing", "codesign", "id-token"]
                .iter()
                .any(|v| details.contains(v))
                || doc["permissions"].get("id-token").is_some()
                || doc["env"]
                    .to_string()
                    .to_ascii_lowercase()
                    .contains("secrets")
            {
                unsupported = true;
                entry
                    .reasons
                    .push("Review credentials or signing outside the test worker.".into())
            }
            if ["arm64", "x64", "amd64", "aarch64", "x86_64"]
                .iter()
                .any(|s| details.contains(s))
            {
                entry.reasons.push("Check processor requirements.".into())
            }
            if unsupported {
                entry.state = "Unsupported".into()
            }
            if entry.state == "Needs changes" {
                entry.reasons.push(
                    "Review tools and dependencies. Only GitterUp’s own test files run here."
                        .into(),
                )
            }
            entry
        })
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
                if file == super::WORKFLOW || file == workflow(Scenario::Project).0 {
                    sources.insert(file.to_owned(), source.to_owned());
                }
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
    fn only_exact_bundled_checks_are_compatible() {
        let old = super::super::COMBINED_PROJECT;
        let project = workflow(Scenario::Project).0;
        assert_eq!(inspect(project, old)[0].state, "Compatible");
        assert_ne!(inspect(project, &format!("{old}\n"))[0].state, "Compatible");
        assert_ne!(
            inspect(workflow(Scenario::Check).0, old)[0].state,
            "Compatible"
        );
        for scenario in [Scenario::Project, Scenario::Check] {
            let (name, source) = workflow(scenario);
            assert_eq!(inspect(name, source)[0].state, "Compatible");
            assert_ne!(inspect(name, &format!("{source}\n"))[0].state, "Compatible");
            assert_ne!(inspect("other.yml", source)[0].state, "Compatible");
        }
    }
    #[test]
    fn classify_each_job_without_returning_scripts_or_secrets() {
        let entries = inspect(
            "test.yml",
            r#"jobs:
  build:
    runs-on: ubuntu-latest
    steps: [{run: "npm test"}]
  deploy:
    runs-on: [self-hosted, Linux, ARM64]
    environment: protected
    steps: [{run: "sudo docker run private-data"}]
  call:
    uses: private-data
  windows:
    runs-on: windows-latest
  matrix:
    strategy: {matrix: {os: [ubuntu-latest]}}
    runs-on: ${{ matrix.os }}
  keys:
    runs-on: ubuntu-latest
    env: {TOKEN: "${{ secrets.private-data }}"}
"#,
        );
        assert_eq!(entries.len(), 6);
        for (name, expected) in [
            ("build", "Needs changes"),
            ("deploy", "Unsupported"),
            ("call", "Unknown"),
            ("windows", "Unsupported"),
            ("matrix", "Unknown"),
            ("keys", "Unsupported"),
        ] {
            assert_eq!(
                entries.iter().find(|e| e.job == name).unwrap().state,
                expected
            )
        }
        let report = serde_json::to_string(&entries).unwrap();
        assert!(!report.contains("private-data") && !report.contains("npm test"));
        for source in ["invalid: [", "jobs: {}", "jobs: {build: {}, build: {}}"] {
            assert_eq!(inspect("other.yml", source)[0].state, "Unknown")
        }
    }
}
