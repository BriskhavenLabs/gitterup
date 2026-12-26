//! Read the local dashboard without opening the job database or contacting GitHub.
pub(crate) mod machines;
pub(crate) mod queue;
pub(crate) mod repos;
pub(crate) mod run;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::HashMap, path::Path, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    project: String,
    projects: Vec<String>,
    overview: Option<Vec<ProjectAlerts>>,
    manager_only: bool,
    allowed: Option<crate::placement::Allowed>,
    #[serde(default)]
    additional: Vec<uuid::Uuid>,
    checks_disabled: bool,
    occupancy: HashMap<String, String>,
    paused: Vec<String>,
    reserved: Option<Vec<String>>,
    worker: Option<Worker>,
    workers: Option<Vec<Worker>>,
    watch: Option<Watch>,
    last_scan: Option<u64>,
    waiting: Option<serde_json::Value>,
    local_capacity: Option<Capacity>,
    jobs: Vec<crate::Job>,
    recovering: Vec<String>,
}
#[derive(Deserialize)]
struct ProjectAlerts {
    name: String,
    alerts: Option<Vec<String>>,
}
#[derive(Deserialize)]
struct Worker {
    id: String,
    name: String,
    online: bool,
    capacity: Option<Capacity>,
}
#[derive(Deserialize)]
struct Capacity {
    free_gib: u64,
    cores: usize,
    busy: bool,
}
#[derive(Deserialize)]
struct Watch {
    #[serde(default)]
    extras: Vec<uuid::Uuid>,
    computer: String,
    queue: bool,
    #[serde(default)]
    first_pending: bool,
    warning: Option<String>,
    review_run: Option<u64>,
}

// Parse only the exact address format written by the manager. Never include
// the input, even partially, in errors or send a session outside loopback.
fn session(address: &str) -> Option<(u16, &str)> {
    let (port, secret) = address
        .trim()
        .strip_prefix("http://127.0.0.1:")?
        .split_once("/#")?;
    let number = port.parse::<u16>().ok()?;
    (number > 0
        && number.to_string() == port
        && secret.len() == 32
        && secret.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some((number, secret))
}

fn text(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_control())
        .take(140)
        .collect()
}

// A worker confirms removal before the manager enters this stage. Keep the
// explanation fixed so a private service error cannot leak into the report.
fn progress_label(job: &crate::Job) -> &str {
    if job.stage == "releasing" {
        "machine removed · checking GitHub for runner release"
    } else {
        &job.stage
    }
}

impl Summary {
    fn computer(&self, id: &str, worker: Option<&Worker>) -> String {
        let mut states = Vec::new();
        if let Some(allowed) = self.allowed {
            let permitted = if id == "local" {
                allowed.local
            } else {
                allowed.worker.is_some_and(|w| w.to_string() == id)
            };
            if self
                .additional
                .iter()
                .any(|worker| worker.to_string() == id)
            {
                let automatic = self.watch.as_ref().is_some_and(|watch| {
                    watch.extras.iter().any(|worker| worker.to_string() == id)
                });
                states.push(
                    if automatic {
                        "automatic and one-time checks"
                    } else {
                        "one-time checks only"
                    }
                    .into(),
                );
            } else if !permitted {
                states.push("not allowed for this project".into());
            }
        }
        if let Some(owner) = self.occupancy.get(id) {
            states.push(format!("reserved for {}", text(owner)));
        } else if self
            .reserved
            .as_ref()
            .is_some_and(|items| items.iter().any(|r| r == id))
        {
            states.push("finishing work".into());
        }
        if self.paused.iter().any(|item| item == id) {
            states.push("paused".into());
        }
        if worker.is_some_and(|w| !w.online) {
            states.push("offline".into());
        }
        let capacity = if id == "local" {
            self.local_capacity.as_ref()
        } else {
            worker
                .filter(|w| w.online)
                .and_then(|w| w.capacity.as_ref())
        };
        if let Some(info) = capacity {
            if info.busy && !self.occupancy.contains_key(id) {
                states.push("busy".into());
            }
            if info.free_gib < crate::machine::RUN_GIB {
                states.push(format!("low disk space ({} GiB free)", info.free_gib));
            }
            if info.cores < 4 {
                states.push("needs four cores".into());
            }
        } else if worker.is_some_and(|w| w.online) {
            states.push("waiting for capacity".into());
        }
        if states.is_empty() {
            "idle".into()
        } else {
            states.join(", ")
        }
    }

    fn lines(&self, now: u64) -> Vec<String> {
        let mut lines = vec![format!("{} · manager connected", text(&self.project))];
        if self.projects.len() > 1 {
            lines.push(format!(
                "{} projects connected · use --selected owner/project to choose one",
                self.projects.len()
            ));
        }
        if !self.manager_only {
            lines.push(format!("This computer · {}", self.computer("local", None)));
        }
        if let Some(w) = &self.worker {
            lines.push(format!(
                "{} · {}",
                text(&w.name),
                self.computer(&w.id, Some(w))
            ));
        } else if self.manager_only {
            lines.push("Connect a computer to run checks".into());
        }
        if self.checks_disabled {
            lines.push("Project checks are off".into());
        } else if let Some(w) = &self.watch {
            let source = if w.queue {
                "GitHub queue"
            } else if w.first_pending {
                "First check pending"
            } else {
                "New code"
            };
            let when = match self.last_scan {
                Some(t) if t <= now => format!("last checked GitHub {}s ago", now - t),
                Some(_) => "check the manager clock".into(),
                None => "waiting for the first lookup".into(),
            };
            lines.push(format!("{source} · {} · {when}", text(&w.computer)));
            if let Some(warning) = &w.warning {
                lines.push(text(warning));
                if w.queue
                    && let Some(id) = w.review_run
                {
                    lines.push(format!(
                        "https://github.com/{}/actions/runs/{id}",
                        text(&self.project)
                    ));
                }
            }
        } else {
            lines.push("Automatic checks are off".into());
        }
        if let Some(item) = &self.waiting {
            lines.extend(queue::brief(self, item, now));
        }
        for (index, j) in self.jobs.iter().enumerate() {
            if index > 0 && j.cleanup == "clean" {
                continue;
            }
            let stage = if j.stage == "releasing" && j.cleanup == "pending" {
                progress_label(j)
            } else if self.recovering.contains(&j.name) {
                "checking cleanup"
            } else if j.stage == "saving" {
                "saving result"
            } else if j.stage == "reconnect" {
                "waiting for reconnection"
            } else if j.cleanup == "blocked" {
                "cleanup needs attention"
            } else if j.no_cleanup {
                "no cleanup needed"
            } else if j.cleanup == "clean" {
                "cleanup verified"
            } else {
                &j.stage
            };
            let result = match (j.result.as_deref(), j.detail.as_deref()) {
                (Some("error"), Some("Lost connection to the paired computer")) => {
                    "worker disconnected"
                }
                (Some(result), _) => result,
                _ => "in progress",
            };
            let run = j
                .run_id
                .map(|id| format!("GitHub run {id}"))
                .unwrap_or_else(|| "Check".into());
            let computer = text(j.worker_name.as_deref().unwrap_or("this computer"));
            let separator = if j.stage == "releasing" {
                "\n  "
            } else {
                " · "
            };
            lines.push(format!(
                "{run} · {computer} · {}{separator}{}",
                text(result),
                text(stage)
            ));
            if j.result.as_deref() == Some("failure") {
                // Report only known step meanings. Never print logs or arbitrary step names.
                lines.push(match j.step_name.as_deref() {
                    Some("Choose project tests") => "Check the project’s test script or npm files.",
                    Some("Install npm dependencies") => "Package installation failed. Tests never started.",
                    Some("Run npm tests") => "Packages installed. The npm test command failed.",
                    Some("Run project tests") => "Project commands failed. Check the first error in the job.",
                    Some("Set up Node") => "Node.js setup failed before project tests started.",
                    Some("Read this revision") => "Project download failed. Check GitHub access.",
                    Some("Check guest isolation" | "Check the new environment") => "Computer safety check failed. Verify the computer before using it again.",
                    Some("Compile and run a small program") => "Sample build failed. Check the build tools.",
                    Some("Exercise failure reporting") => "This failure was requested to test reporting.",
                    _ => "Review the failed run on GitHub.",
                }.into());
                if let Some(run) = j.run_id
                    && crate::github::valid_repo(&self.project)
                {
                    let suffix = j
                        .failed_job
                        .map(|id| format!("/job/{id}"))
                        .unwrap_or_default();
                    lines.push(format!(
                        "https://github.com/{}/actions/runs/{run}{suffix}",
                        self.project
                    ));
                }
            }
            if let Some(seconds) = j.execution_seconds {
                lines.push(format!("Local job time · {seconds}s"));
            }
            let timing = [
                ("Local queue", j.local_wait),
                ("Prepare", j.prepare_seconds),
                ("GitHub wait", j.github_wait),
                ("Cleanup", j.cleanup_seconds),
            ]
            .into_iter()
            .filter_map(|(name, value)| value.map(|s| format!("{name} {s}s")))
            .collect::<Vec<_>>();
            if !timing.is_empty() {
                let overlap = if j.queued_job.is_some()
                    && j.github_wait.is_some()
                    && j.prepare_seconds.is_some()
                {
                    " (GitHub wait includes preparation)"
                } else {
                    ""
                };
                lines.push(format!("{}{overlap}", timing.join(" · ")));
            }
            if j.cleanup == "blocked"
                && let Some(help) = &j.cleanup_help
            {
                lines.push(text(help));
            }
        }
        lines
    }
}

/// Print a bounded summary for a running manager in the given data directory.
/// Accept an optional connected project. Return errors for unavailable sessions,
/// unrecognized projects or invalid replies. Never start jobs or open a browser.
pub(crate) async fn show(root: &Path, selected: Option<&str>) -> Result<()> {
    let state = Session::open(root)?.read(selected).await?;
    for line in state.lines(crate::now()) {
        println!("{line}");
    }
    Ok(())
}

/// Read the running manager at root for a selected project or all connected
/// projects. Print the requested number of days as text or JSON. Reject any
/// missing project or incompatible response before printing partial results.
pub(crate) async fn report(
    root: &Path,
    selected: Option<&str>,
    days: u32,
    json: bool,
) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    let projects = if selected.is_some() {
        vec![state.project]
    } else {
        state.projects
    };
    let mut reports = Vec::new();
    for project in projects {
        let response = session
            .request(reqwest::Method::GET, &format!("report/{days}"))
            .query(&[("project", &project)])
            .send()
            .await
            .context("Cannot reach the manager.")?;
        ensure!(
            response.status().is_success(),
            "Cannot read history. Check the manager version and project selection."
        );
        let report: crate::report::Report =
            response.json().await.context("Unexpected report format.")?;
        ensure!(
            report.project == project && report.days == days,
            "Unexpected report scope."
        );
        reports.push(report);
    }
    if json {
        println!("{}", serde_json::to_string(&reports)?);
    } else {
        for report in reports {
            for line in report.lines() {
                println!("{}", text(&line));
            }
        }
    }
    Ok(())
}

/// Print current alerts from the running manager at root for one selected project
/// or all connected projects. Return whether any need attention. Fail if the
/// session is unavailable or the manager cannot report every requested project.
pub(crate) async fn alerts(root: &Path, selected: Option<&str>) -> Result<bool> {
    let state = Session::open(root)?.read(selected).await?;
    let overview = state
        .overview
        .context("Update the manager to read project alerts")?;
    ensure!(
        !state.projects.is_empty()
            && state.projects.iter().eq(overview.iter().map(|p| &p.name))
            && selected.is_none_or(|s| state.projects.iter().any(|p| p == s)),
        "Incomplete project list. Update the manager to read alerts."
    );
    let mut lines = Vec::new();
    for p in overview {
        if selected.is_some_and(|s| s != p.name) {
            continue;
        }
        let messages = p
            .alerts
            .context("Update the manager to read project alerts")?;
        if !messages.is_empty() {
            let reasons = messages
                .iter()
                .map(|s| text(s))
                .collect::<Vec<_>>()
                .join(" · ");
            lines.push(format!("{} · {reasons}", text(&p.name)));
        }
    }
    if lines.is_empty() {
        println!("No projects need attention.");
        return Ok(false);
    }
    for line in lines {
        println!("{line}");
    }
    Ok(true)
}

struct Session {
    port: u16,
    secret: String,
    client: reqwest::Client,
}
impl Session {
    fn open(root: &Path) -> Result<Self> {
        // Stopped services leave the previous session file behind. Refuse to
        // contact a different local process which might have reused that port.
        let lock = std::fs::File::open(root.join("manager.lock"))
            .context("Start the desktop or Compose manager first")?;
        match fs2::FileExt::try_lock_shared(&lock) {
            Ok(()) => {
                anyhow::bail!("The manager is stopped. Start it before checking live status.")
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e.into()),
        }
        let address = std::fs::read_to_string(root.join("dashboard.url"))
            .context("Start the desktop or Compose manager first")?;
        let (port, secret) =
            session(&address).context("Invalid local session. Restart the manager.")?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4))
            .build()?;
        Ok(Self {
            port,
            secret: secret.to_owned(),
            client,
        })
    }
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("http://127.0.0.1:{}/api/{path}", self.port))
            .header("x-gitterup", &self.secret)
    }
    async fn read(&self, selected: Option<&str>) -> Result<Summary> {
        let mut req = self.request(reqwest::Method::GET, "status");
        if let Some(project) = selected {
            ensure!(
                crate::github::valid_repo(project),
                "Use --selected owner/project"
            );
            req = req.query(&[("project", project)]);
        }
        let response = req.send().await.map_err(|_| {
            anyhow::anyhow!("Cannot reach the local manager. Check that it is running.")
        })?;
        ensure!(
            response.status() != reqwest::StatusCode::FORBIDDEN,
            "Choose a connected project with --selected owner/project"
        );
        ensure!(
            response.status().is_success(),
            "Cannot read the local session. Check the manager and try again."
        );
        let state: Summary = response.json().await.map_err(|_| {
            anyhow::anyhow!("Unexpected manager response. Check the installed version.")
        })?;
        ensure!(
            selected.is_none_or(|name| name == state.project),
            "The manager returned a different project"
        );
        Ok(state)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_exact_loopback_sessions() {
        let secret = "a".repeat(32);
        assert_eq!(
            session(&format!("http://127.0.0.1:1234/#{secret}")),
            Some((1234, secret.as_str()))
        );
        for bad in [
            "http://example.invalid:1234/",
            "http://127.0.0.1:1234/other",
            "http://127.0.0.1:1234@example.invalid/",
            "http://127.0.0.1:0/",
            "http://localhost:1234/",
        ] {
            assert!(session(&format!("{bad}#{secret}")).is_none());
        }
        assert!(session("http://127.0.0.1:1234/#short").is_none());
    }

    #[test]
    fn local_capacity_and_pause_are_independent() {
        let mut state: Summary = serde_json::from_value(serde_json::json!({
            "project":"example/site","projects":["example/site"],"managerOnly":false,
            "checksDisabled":false,"occupancy":{},"paused":["local"],"jobs":[],"recovering":[],
            "localCapacity":{"cores":2,"free_gib":11,"busy":false}
        }))
        .unwrap();
        assert_eq!(
            state.computer("local", None),
            "paused, low disk space (11 GiB free), needs four cores"
        );
        state.paused.clear();
        assert_eq!(
            state.computer("local", None),
            "low disk space (11 GiB free), needs four cores"
        );
        state.local_capacity = Some(Capacity {
            cores: 4,
            free_gib: 15,
            busy: false,
        });
        assert_eq!(state.computer("local", None), "idle");
    }

    #[test]
    fn keep_cleanup_and_result_separate_and_omit_private_details() {
        let mut job = crate::Job::new("example/site", crate::Scenario::Project);
        job.result = Some("success".into());
        job.stage = "attention".into();
        job.cleanup = "blocked".into();
        job.detail = Some("private detail".into());
        job.finished = Some(100);
        job.execution_seconds = Some(12);
        job.github_wait = Some(25);
        job.prepare_seconds = Some(10);
        job.queued_job = Some(43);
        let summary:Summary=serde_json::from_value(serde_json::json!({
            "project":"example/site","projects":["example/site"],"managerOnly":false,
            "checksDisabled":false,"occupancy":{"local":"example/site"},"paused":["paired"],
            "worker":{"id":"paired","name":"Build\nMac","online":true,"capacity":{"cores":4,"free_gib":10,"busy":false}},
            "watch":{"computer":"Build Mac","queue":true,"warning":"Review this request.","review_run":42},"lastScan":100,
            "waiting":{"sha":"private revision"},"jobs":[job],"recovering":[]
        })).unwrap();
        let output = summary.lines(111).join("\n");
        assert!(output.contains("Local job time · 12s"));
        assert!(
            output.contains("Prepare 10s · GitHub wait 25s (GitHub wait includes preparation)")
        );
        assert!(output.contains("success · cleanup needs attention"));
        assert!(output.contains("BuildMac · paused, low disk space"));
        assert!(output.contains("reserved for example/site"));
        assert!(output.contains("last checked GitHub 11s ago"));
        assert!(output.contains("https://github.com/example/site/actions/runs/42"));
        assert!(output.contains("Waiting request · see queue show"));
        assert!(!output.contains("private"));
        let mut state = summary;
        state.jobs[0].run_id = Some(71);
        state.jobs[0].failed_job = Some(83);
        state.jobs[0].result = Some("failure".into());
        for (step, expected) in [
            ("Install npm dependencies", "Tests never started"),
            ("Run npm tests", "Packages installed"),
            ("private value", "Review the failed run"),
        ] {
            state.jobs[0].step_name = Some(step.into());
            let output = state.lines(111).join("\n");
            assert!(output.contains(expected) && !output.contains("private"));
            assert!(output.contains("https://github.com/example/site/actions/runs/71/job/83"));
        }
        let job = &mut state.jobs[0];
        job.finished = None;
        job.stage = "releasing".into();
        job.cleanup = "pending".into();
        job.result = Some("error".into());
        job.detail = Some("Lost connection to the paired computer".into());
        let status = state.lines(112).join("\n");
        assert!(status.contains(
            "worker disconnected\n  machine removed · checking GitHub for runner release"
        ));
        state.jobs[0].detail = Some("private".into());
        let output = state.lines(113).join("\n");
        assert!(output.contains("error\n  machine removed"));
        assert!(!output.contains("private"));
    }
}
