//! GitterUp manager. The database records ownership before external side effects.
mod connection;
mod github;
mod images;
mod link;
mod live;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod mac_lima;
mod machine;
mod organizations;
mod placement;
mod preflight;
mod report;
mod server;
mod setup;
mod software;
#[cfg(all(unix, any(target_os = "linux", test)))]
mod volume_keys;
mod waiting;
mod watch;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use github::Github;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::time::sleep;
use uuid::Uuid;

#[derive(Parser)]
#[command(version)]
struct Options {
    #[arg(long, env = "GITTERUP_PROJECT", default_value = "")]
    project: String,
    /// Choose one connected owner/project for a terminal command.
    #[arg(long)]
    selected: Option<String>,
    #[arg(long, env = "GITTERUP_IMAGE", default_value = "gitterup-base")]
    image: String,
    #[arg(long, env = "GITTERUP_DATA")]
    data: Option<PathBuf>,
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Join a manager using the installer’s one-time code on standard input.
    Enroll,
    /// Scan the local network for GitterUp managers currently open for pairing.
    Discover,
    /// Print GitHub organizations visible to the local `gh` CLI as JSON.
    GhOrgs,
    /// Check whether a GitHub organization exists before opening browser setup.
    CheckOrg { name: String },
    /// Check hardware and optionally prepare and verify the default image.
    Preflight {
        /// Report processor, memory and disk limits without creating files or starting tools.
        #[arg(long, conflicts_with_all = ["prepare", "cleanup"])]
        resources: bool,
        #[arg(long)]
        prepare: bool,
        /// Remove only an interrupted setup guest without starting a download.
        #[arg(long, conflicts_with = "prepare")]
        cleanup: bool,
    },
    /// Send a new worker identity through a trusted pipe.
    Invite {
        #[arg(long)]
        listen: std::net::SocketAddrV4,
        #[arg(long)]
        name: String,
    },
    /// Accept a worker identity from a trusted pipe.
    Join,
    /// Connect to the manager as an unattended worker.
    Agent,
    /// Connect a private GitHub App to the manager.
    Connect {
        /// Register a new organization in the Compose setup service without replacing any account.
        #[arg(long, requires = "org", conflicts_with = "desktop")]
        add: bool,
        #[arg(long)]
        org: Option<String>,
        #[arg(long)]
        desktop: bool,
    },
    /// Manage this computer's reusable image without stopping its service.
    Image {
        #[command(subcommand)]
        action: images::Action,
    },
    /// Idempotently prepare the sealed macOS ARM64 Tart base image on Apple Silicon Macs.
    PrepareMacos {
        /// Rebuild and replace an existing macOS base image.
        #[arg(long)]
        force: bool,
    },
    /// Prepare a clean Linux image for this Mac.
    Init,
    /// Accept one registration over a trusted pipe. No management credential required.
    Worker,
    /// Check access and the machine without starting a workflow.
    Doctor,
    /// Start one disposable worker and follow the result.
    Run {
        #[arg(long, value_enum, default_value = "check")]
        scenario: Scenario,
        /// Submit one check through the running manager and wait for cleanup.
        #[arg(long)]
        live: bool,
        /// Choose local, paired, either, available or an allowed machine ID with --live.
        #[arg(long, requires = "live")]
        on: Option<String>,
    },
    /// Start the local dashboard.
    Serve {
        #[arg(long, default_value_t = 5783)]
        port: u16,
        /// Write the local window address to the private data directory.
        #[arg(long)]
        desktop: bool,
        /// Only run checks on a paired worker.
        #[arg(long)]
        manager_only: bool,
        /// Use the isolated network and credential mount supplied by Compose.
        #[arg(long, conflicts_with = "desktop")]
        container: bool,
    },
    /// Reconcile a check after the manager was interrupted. Never replay it.
    Recover,
    /// List connected projects or review their existing workflows without changes.
    Repos {
        #[command(subcommand)]
        action: live::repos::Action,
    },
    /// Inspect, submit or cancel a waiting request on the running manager.
    Queue {
        #[command(subcommand)]
        action: live::queue::Action,
    },
    /// List, drain or resume build computers on the running manager.
    Machines {
        #[command(subcommand)]
        action: live::machines::Action,
    },
    /// Summarize stored attempts by project and computer on the running manager.
    Report {
        /// Number of preceding days to include. Use 0 for all history.
        #[arg(long, default_value_t=30, value_parser=clap::value_parser!(u32).range(0..=3650))]
        days: u32,
        /// Print counts and timing samples as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List projects needing attention on this manager. Use --selected to limit the report.
    Alerts {
        /// Exit with code 3 if any project needs attention.
        #[arg(long)]
        check: bool,
    },
    /// Show recent jobs without connecting to GitHub.
    Status {
        /// Read a short summary from the running desktop or Compose manager instead.
        #[arg(long)]
        live: bool,
    },
}
#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Scenario {
    Check,
    Project,
    Failure,
    Cancellation,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Job {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manager_build: Option<software::Build>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker_build: Option<software::Build>,
    #[serde(default)]
    os: link::GuestOs,
    #[serde(default)]
    arch: link::Architecture,
    #[serde(default)]
    template: Option<String>,
    name: String,
    project: String,
    scenario: Scenario,
    stage: String,
    started: u64,
    finished: Option<u64>,
    sha: String,
    run_id: Option<u64>,
    #[serde(default)]
    queued_job: Option<u64>,
    #[serde(default)]
    queued_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workflow_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    job_name: Option<String>,
    #[serde(default)]
    waiting_id: Option<Uuid>,
    runner_id: Option<u64>,
    result: Option<String>,
    detail: Option<String>,
    #[serde(default)]
    execution_seconds: Option<u64>,
    local_wait: Option<u64>,
    github_wait: Option<u64>,
    prepare_seconds: Option<u64>,
    cleanup_started: Option<u64>,
    cleanup_seconds: Option<u64>,
    #[serde(default)]
    step_name: Option<String>,
    #[serde(default)]
    failed_job: Option<u64>,
    #[serde(default)]
    worker_id: Option<Uuid>,
    #[serde(default)]
    worker_name: Option<String>,
    #[serde(default)]
    automatic: bool,
    #[serde(default)]
    repo_id: Option<u64>,
    #[serde(default)]
    branch: Option<String>,
    cleanup: String,
    #[serde(default)]
    no_cleanup: bool,
    #[serde(default)]
    cleanup_help: Option<String>,
}
impl Job {
    fn new(project: &str, scenario: Scenario) -> Self {
        Self {
            manager_build: software::current(),
            worker_build: None,
            os: link::GuestOs::native(),
            arch: link::Architecture::native(),
            template: None,
            name: machine::guest_name(),
            project: project.into(),
            scenario,
            stage: "checking".into(),
            started: now(),
            finished: None,
            sha: String::new(),
            run_id: None,
            queued_job: None,
            queued_label: None,
            workflow_name: None,
            job_name: None,
            waiting_id: None,
            runner_id: None,
            result: None,
            detail: None,
            execution_seconds: None,
            local_wait: None,
            github_wait: None,
            prepare_seconds: None,
            cleanup_started: None,
            cleanup_seconds: None,
            step_name: None,
            failed_job: None,
            worker_id: None,
            worker_name: None,
            automatic: false,
            repo_id: None,
            branch: None,
            cleanup: "pending".into(),
            no_cleanup: false,
            cleanup_help: None,
        }
    }

    /// Format a display title matching the dashboard Recent Builds feed.
    fn display_title(&self) -> String {
        let wf = self
            .workflow_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let jn = self
            .job_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (wf, jn) {
            (Some(w), Some(j)) if w.eq_ignore_ascii_case(j) => j.to_owned(),
            (Some(w), Some(j)) => format!("{w} · {j}"),
            (_, Some(j)) => j.to_owned(),
            (Some(w), _) => w.to_owned(),
            (None, None) => match self.scenario {
                Scenario::Project => "Project check".into(),
                Scenario::Check => "Machine check".into(),
                Scenario::Failure => "Failure test".into(),
                Scenario::Cancellation => "Cancellation test".into(),
            },
        }
    }

    /// Build a non-secret live activity summary for a paired worker's UI and tray tooltip.
    fn worker_activity(&self, stage: &str) -> link::WorkerActivity {
        link::WorkerActivity {
            project: self.project.clone(),
            title: self.display_title(),
            stage: stage.to_owned(),
            started_at: self.started,
        }
    }
}

/// Computers approved for a check. Either pins the paired identity
/// shown on the dashboard and also permits local execution. Fleet picks
/// any free computer in the shared FIFO pool matching the job's OS/arch.
pub(crate) enum Target {
    Local,
    Paired,
    Worker(Uuid),
    Either(Uuid),
    Available(Uuid),
    Fleet,
}

impl Target {
    fn fixed(remote: bool) -> Self {
        if remote { Self::Paired } else { Self::Local }
    }
}

struct Reservation {
    saving: bool,
    project_key: String,
    job: String,
    stop: Option<tokio::sync::watch::Sender<bool>>,
}
type Active = Arc<Mutex<HashMap<Option<Uuid>, Reservation>>>;

fn computer_key(id: Option<Uuid>) -> String {
    id.map(|id| id.to_string())
        .unwrap_or_else(|| "local".into())
}

#[derive(Clone)]
struct Manager {
    serving: bool,
    service_root: Option<PathBuf>,
    manager_only: bool,
    db: Arc<Mutex<Connection>>,
    gh: Github,
    project: String,
    image: String,
    active: Active,
    scans: watch::Scans,
    computers: link::pairing::Computers,
}
impl Manager {
    fn checks_disabled(&self) -> Result<bool> {
        Ok(self.db.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM disabled_projects WHERE project=?1)",
            [self.storage_key()],
            |r| r.get(0),
        )?)
    }
    fn require_checks(&self) -> Result<()> {
        ensure!(!self.checks_disabled()?, "Checks are off for this project");
        Ok(())
    }
    fn set_checks(&self, enabled: bool) -> Result<()> {
        // Serialize with both manual and automatic reservations. Existing jobs
        // retain their registrations until cleanup finishes.
        let _guard = self.active.lock().unwrap();
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let key = self.storage_key();
        if enabled {
            tx.execute("DELETE FROM disabled_projects WHERE project=?1", [&key])?;
        } else {
            tx.execute(
                "INSERT OR IGNORE INTO disabled_projects(project) VALUES (?1)",
                [&key],
            )?;
            tx.execute("DELETE FROM watches WHERE project=?1", [&key])?;
            tx.execute("DELETE FROM waiting WHERE project=?1", [&key])?;
        }
        tx.commit()?;
        Ok(())
    }
    fn paused(&self) -> Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut statement = db.prepare("SELECT computer FROM paused ORDER BY computer")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    fn is_paused(&self, worker: Option<Uuid>) -> Result<bool> {
        let key = worker
            .map(|id| id.to_string())
            .unwrap_or_else(|| "local".to_string());
        Ok(self.paused()?.contains(&key))
    }
    fn set_paused(&self, key: &str, paused: bool) -> Result<()> {
        // Serialize with reservation so work already accepted can finish.
        let _guard = self.active.lock().unwrap();
        ensure!(
            (key == "local" && !self.manager_only)
                || self
                    .computers
                    .workers()
                    .iter()
                    .any(|w| w.id.to_string() == key),
            "This computer is no longer paired"
        );
        let sql = if paused {
            "INSERT OR IGNORE INTO paused(computer) VALUES(?1)"
        } else {
            "DELETE FROM paused WHERE computer=?1"
        };
        self.db.lock().unwrap().execute(sql, [key])?;
        Ok(())
    }
    fn current_image(&self) -> Result<String> {
        images::selected(&self.computers.root, &self.image)
    }
    fn storage_key(&self) -> String {
        self.gh.storage_key(&self.project)
    }
    fn save(&self, job: &Job) -> Result<()> {
        self.db.lock().unwrap().execute("INSERT INTO jobs(name,project,body) VALUES(?1,?2,?3) ON CONFLICT(name) DO UPDATE SET body=excluded.body",
            rusqlite::params![job.name,self.gh.storage_key(&job.project),serde_json::to_string(job)?])?;
        Ok(())
    }
    fn jobs(&self) -> Result<Vec<Job>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare(
            // Keep the latest project result reachable even after many machine checks.
            "SELECT body FROM jobs WHERE rowid IN (
                SELECT rowid FROM jobs WHERE project=?1 AND json_extract(body,'$.cleanup') IS NOT 'clean'
                UNION SELECT rowid FROM (SELECT rowid FROM jobs WHERE project=?1 ORDER BY rowid DESC LIMIT 50)
                UNION SELECT rowid FROM (SELECT rowid FROM jobs WHERE project=?1
                    AND json_extract(body,'$.scenario')='project' AND json_extract(body,'$.finished') IS NOT NULL
                    ORDER BY rowid DESC LIMIT 1))
            ORDER BY rowid DESC",
        )?;
        let rows = stmt.query_map([self.storage_key()], |r| r.get::<_, String>(0))?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    fn fleet_jobs(&self, keys: &[String], limit: usize) -> Result<Vec<Job>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare(
            "SELECT body FROM jobs WHERE rowid IN (
                SELECT rowid FROM jobs WHERE project IN (SELECT value FROM json_each(?1))
                    AND json_extract(body,'$.cleanup') IS NOT 'clean'
                UNION SELECT rowid FROM (
                    SELECT rowid FROM jobs WHERE project IN (SELECT value FROM json_each(?1))
                    ORDER BY rowid DESC LIMIT ?2
                )
            ) ORDER BY rowid DESC",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![serde_json::to_string(keys)?, limit as i64],
            |r| r.get::<_, String>(0),
        )?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    fn paired(&self, id: Uuid) -> Result<link::Link> {
        self.computers
            .find(id)
            .context("The paired computer has changed")
    }
    // Prefer the paired worker so the owner's computer stays free. The caller
    // holds the reservation lock while checking both slots.
    fn available_target(
        &self,
        id: Uuid,
        local_ready: bool,
        active: &HashMap<Option<Uuid>, Reservation>,
    ) -> Result<bool> {
        ensure!(
            !self.manager_only,
            "Review this setting on the dedicated manager."
        );
        let paired = self
            .computers
            .find(id)
            .context("Pairing changed. Review the computers before running checks.")?;
        let occupied = self.occupancy()?;
        let paused = self.paused()?;
        let free = |id| {
            let key = crate::computer_key(id);
            !active.contains_key(&id) && !occupied.contains_key(&key) && !paused.contains(&key)
        };
        if free(Some(id)) && paired.capacity().is_some_and(|info| info.available()) {
            return Ok(true);
        }
        ensure!(
            free(None) && local_ready,
            "Neither computer is available. Wait for cleanup or check pauses and disk space."
        );
        Ok(false)
    }

    fn start(
        &self,
        scenario: Scenario,
        remote: bool,
    ) -> Result<(Job, tokio::sync::watch::Receiver<bool>)> {
        self.reserve(scenario, Target::fixed(remote), None)
    }
    fn reserve(
        &self,
        scenario: Scenario,
        target: Target,
        revision: Option<(Uuid, String, Option<github::queue::Ticket>)>,
    ) -> Result<(Job, tokio::sync::watch::Receiver<bool>)> {
        self.reserve_request(scenario, target, revision, None)
    }
    fn reserve_request(
        &self,
        scenario: Scenario,
        target: Target,
        revision: Option<(Uuid, String, Option<github::queue::Ticket>)>,
        waiting: Option<&waiting::Waiting>,
    ) -> Result<(Job, tokio::sync::watch::Receiver<bool>)> {
        ensure!(
            matches!(
                target,
                Target::Paired | Target::Worker(_) | Target::Available(_) | Target::Fleet
            ) || !self.manager_only,
            "Choose a paired computer"
        );
        // Hold through persistence. The updater takes the exclusive lock before
        // checking for unfinished jobs, so it cannot miss a new reservation.
        let _permit = self
            .service_root
            .as_deref()
            .map(service_permit)
            .transpose()?;
        let mut lock = self.active.lock().unwrap();
        self.require_checks()?;
        let chosen = match target {
            Target::Fleet => {
                let (version, _, ticket) = revision
                    .as_ref()
                    .context("Fleet placement requires an automatic queue ticket")?;
                let w = self
                    .watch()?
                    .context("Automatic checks have been turned off")?;
                ensure!(
                    w.version_matches(*version) && w.is_fleet(),
                    "Automatic checks changed."
                );
                let (os, arch) = ticket
                    .as_ref()
                    .map(|t| (t.os, t.arch))
                    .unwrap_or((link::GuestOs::Linux, None));
                let local_os = if !self.manager_only {
                    let cap = link::Capacity::current(false);
                    if !self.serving || cap.available() {
                        cap.supported_oses()
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                self.pick_computer(&w, os, arch, &local_os, &lock)?
                    .context("No matching computer is ready for this job's platform.")?
            }
            Target::Available(primary) if waiting.is_none() => Some(match &revision {
                Some((version, _, _)) => self.scheduled_worker(primary, *version, &lock)?,
                None => self.free_worker(primary, &self.additional()?, &lock)?,
            }.context("No allowed paired computer is ready. Check connections, pauses and free space.")?),
            Target::Worker(id) if revision.is_none() && self.additional()?.contains(&id) => {
                Some(id)
            }
            _ => {
                self.require_target(&target)?;
                match target {
                    Target::Local => None,
                    Target::Worker(id) => Some(id),
                    Target::Paired => {
                        Some(self.allowed()?.worker.context("Choose a paired computer")?)
                    }
                    Target::Either(id) => self
                        .available_target(id, link::Capacity::current(false).available(), &lock)?
                        .then_some(id),
                    Target::Available(_) | Target::Fleet => {
                        anyhow::bail!("Choose a fixed computer for automatic checks.")
                    }
                }
            }
        };
        let mut job = Job::new(&self.project, scenario);
        let mut report = None;
        if let Some(id) = chosen {
            let worker = self
                .computers
                .find(id)
                .filter(|w| w.online())
                .context("The paired computer is offline")?;
            report = worker.capacity();
            job.os = report.as_ref().map(|c| c.os).unwrap_or_default();
            job.arch = report.as_ref().map(|c| c.arch).unwrap_or_default();
            job.worker_id = Some(worker.id);
            job.worker_name = Some(worker.name.clone());
        }
        if let Some((_, _, Some(ticket))) = &revision {
            let supports = match (&chosen, &report) {
                (Some(_), Some(cap)) => cap.matches(ticket.os, ticket.arch),
                (Some(_), None) => {
                    ticket.os == link::GuestOs::Linux
                        && ticket
                            .arch
                            .is_none_or(|wanted| wanted == link::Architecture::Arm64)
                }
                (None, _) => link::Capacity::current(false).matches(ticket.os, ticket.arch),
            };
            ensure!(
                supports,
                "The selected computer does not match the job's platform"
            );
            job.os = ticket.os;
        }
        ensure!(
            !lock.contains_key(&job.worker_id),
            "This computer is running another check"
        );
        ensure!(
            !self.occupancy()?.contains_key(&computer_key(job.worker_id)),
            "This computer still needs cleanup"
        );
        ensure!(
            !self.is_paused(job.worker_id)?,
            "Resume this computer before starting another check"
        );
        // Permissions, cleanup and administrative pauses take precedence
        // over temporary resource limits. Older workers may only acknowledge
        // pings, so they still check their own disk during preparation.
        if let Some(report) = report {
            report.require_available()?;
        } else if chosen.is_none() && self.serving {
            link::Capacity::current(false).require_available()?;
        }
        let (tx, rx) = tokio::sync::watch::channel(false);
        if let Some((version, sha, ticket)) = revision {
            if let Some(ticket) = ticket {
                job.run_id = Some(ticket.run);
                job.queued_job = Some(ticket.job);
                job.queued_label = Some(ticket.label);
                job.branch = Some(ticket.branch);
                job.workflow_name = (!ticket.workflow_name.is_empty()).then_some(ticket.workflow_name);
                job.job_name = (!ticket.job_name.is_empty()).then_some(ticket.job_name);
            }
            self.claim(version, sha, &mut job)?
        } else if let Some(item) = waiting {
            self.promote(item, &mut job)?;
        } else {
            self.save(&job)?
        }
        lock.insert(
            job.worker_id,
            Reservation {
                saving: false,
                project_key: self.storage_key(),
                job: job.name.clone(),
                stop: Some(tx),
            },
        );
        Ok((job, rx))
    }
    // Include interrupted jobs even after the in-memory reservation disappears.
    fn occupancy(&self) -> Result<HashMap<String, String>> {
        let db = self.db.lock().unwrap();
        let mut stmt=db.prepare("SELECT COALESCE(json_extract(body,'$.worker_id'),'local'),
            json_extract(body,'$.project') FROM jobs WHERE json_extract(body,'$.cleanup') IS NOT 'clean'")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    fn cancel(&self, name: &str) -> Result<()> {
        let key = self.storage_key();
        let active = self.active.lock().unwrap();
        let reservation = active
            .values()
            .find(|entry| entry.job == name && entry.project_key == key)
            .context("That job is no longer running in this project")?;
        ensure!(
            !reservation.saving,
            "The check has ended and its result is being saved"
        );
        reservation
            .stop
            .as_ref()
            .context("Cleanup is already running")?
            .send(true)?;
        Ok(())
    }
    fn release(&self, job: &Job) {
        let mut active = self.active.lock().unwrap();
        if active
            .get(&job.worker_id)
            .is_some_and(|r| r.job == job.name && r.project_key == self.storage_key())
        {
            active.remove(&job.worker_id);
        }
    }
    fn step(&self, j: &mut Job, stage: &str) -> Result<()> {
        if j.stage != stage {
            eprintln!("{}  {stage}", j.name);
            j.stage = stage.to_string();
        }
        self.save(j)
    }
    async fn execute(
        &self,
        j: &mut Job,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<()> {
        if j.worker_id.is_none() {
            let image = if j.os == link::GuestOs::Macos {
                std::env::var("GITTERUP_MACOS_IMAGE")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| machine::MACOS_BASE_IMAGE.to_owned())
            } else {
                self.current_image()?
            };
            machine::ready_for(j.os, &image).await?;
            j.template = Some(image);
        }
        let (branch, sha, repo) = if j.queued_job.is_some() {
            self.gh.private_head(j.repo_id).await?
        } else {
            self.gh.inspect(j.scenario).await?
        };
        ensure!(
            (!j.automatic && j.waiting_id.is_none())
                || (j.repo_id == Some(repo)
                    && (j.queued_job.is_some()
                        || (j.sha == sha && j.branch.as_ref() == Some(&branch)))),
            "The project changed before the check started"
        );
        // Automatic candidates passed the test check before being claimed, and
        // the identity and revision above still match. Saved local requests can
        // predate this check, so validate them again on promotion.
        if j.scenario == Scenario::Project
            && !j.automatic
            && j.queued_job.is_none()
            && !*stop.borrow()
        {
            self.gh.require_tests(&sha).await?;
        }
        if j.queued_job.is_none() {
            j.sha = sha;
        }
        // A worker can restart between its last heartbeat and this request.
        // Confirm the connection before any guest or dispatch side effects.
        let remote = match j.worker_id {
            Some(id) if !*stop.borrow() => Some(self.paired(id)?.ready_assignment().await?),
            _ => None,
        };
        if j.queued_job.is_some() {
            self.gh.verify_waiting(j).await?;
        }
        if *stop.borrow() {
            if j.queued_job.is_some()
                && let Some(id) = j.run_id
            {
                self.gh.verify_waiting(j).await?;
                self.gh.cancel(id).await?;
            }
            j.result = Some("cancelled".into());
            return Ok(());
        }
        j.worker_build = match &remote {
            Some(worker) => worker.preparation_build(j.os, j.arch)?,
            None => j.manager_build.clone(),
        };
        self.step(j, "preparing")?;
        let mut last_activity_stage: Option<&'static str> = None;
        let preparing = Instant::now();
        if let Some(worker) = &remote {
            worker
                .send_activity(Some(j.worker_activity("Preparing")))
                .await;
            last_activity_stage = Some("Preparing");
            worker.request(j.os.prepare(j.arch, j.name.clone())?).await?;
        } else {
            machine::prepare_for(
                j.os,
                j.template.as_deref().context("Missing worker image")?,
                &j.name,
            )
            .await?;
        }
        j.prepare_seconds = Some(preparing.elapsed().as_secs());
        if *stop.borrow() {
            if j.queued_job.is_some()
                && let Some(id) = j.run_id
            {
                self.gh.verify_waiting(j).await?;
                self.gh.cancel(id).await?;
            }
            j.result = Some("cancelled".into());
            return Ok(());
        }
        if j.queued_job.is_none() {
            self.step(j, "dispatching")?;
            j.run_id = self.gh.dispatch(j, &branch).await?;
        }
        self.save(j)?;
        let start = Instant::now();
        let mut listener: Option<tokio::process::Child> = None;
        let mut cancelled = false;
        let mut exited = None;
        let mut failures = 0;
        let mut refreshed = None;
        loop {
            ensure!(
                start.elapsed()
                    < Duration::from_secs(if j.scenario == Scenario::Project {
                        1080
                    } else {
                        480
                    }),
                "Check timed out"
            );
            if let Some(worker) = &remote {
                ensure!(worker.connected(), "Lost connection to the paired computer")
            }
            let run = match self.gh.run(j).await {
                Ok(Some(r)) => {
                    failures = 0;
                    r
                }
                Ok(None) => {
                    ensure!(
                        start.elapsed() < Duration::from_secs(60),
                        "GitHub did not return a run"
                    );
                    sleep(Duration::from_secs(2)).await;
                    continue;
                }
                Err(e) if failures < 3 => {
                    failures += 1;
                    eprintln!("Waiting for GitHub: {e}");
                    sleep(Duration::from_secs(3)).await;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let id = run["id"].as_u64().context("Missing run ID")?;
            j.run_id = Some(id);
            self.save(j)?;
            let queued_record = if j.queued_job.is_some() {
                self.gh.queued_job_record(j).await.ok().flatten()
            } else {
                None
            };
            if let Some(record) = &queued_record
                && record["status"] == "completed"
            {
                self.record_result(j, record["conclusion"].as_str()).await;
                if let Some(mut process) = listener.take() {
                    let _ = tokio::time::timeout(Duration::from_secs(8), process.wait()).await;
                }
                return Ok(());
            }
            if run["status"] == "completed" {
                let conclusion = queued_record
                    .as_ref()
                    .and_then(|r| r["conclusion"].as_str())
                    .or_else(|| run["conclusion"].as_str());
                self.record_result(j, conclusion).await;
                if let Some(mut process) = listener.take() {
                    let _ = tokio::time::timeout(Duration::from_secs(8), process.wait()).await;
                }
                return Ok(());
            }
            let auto_cancel =
                j.scenario == Scenario::Cancellation && run["status"] == "in_progress";
            if !cancelled && (*stop.borrow() || auto_cancel) {
                self.step(j, "cancelling")?;
                self.gh.cancel(id).await?;
                cancelled = true;
            }
            if !cancelled && j.runner_id.is_none() {
                self.step(j, "connecting")?;
                if let Some(worker) = &remote
                    && last_activity_stage != Some("Connecting")
                {
                    worker
                        .send_activity(Some(j.worker_activity("Connecting")))
                        .await;
                    last_activity_stage = Some("Connecting");
                }
                if j.queued_job.is_some() {
                    self.gh.verify_waiting(j).await?;
                }
                let (runner, config) = self.gh.registration(j).await?;
                j.runner_id = Some(runner);
                self.save(j)?;
                if let Some(worker) = &remote {
                    worker
                        .request(link::Command::Start(j.name.clone(), config))
                        .await?;
                } else {
                    listener = Some(machine::listen_for(j.os, &j.name, config).await?);
                }
            }
            let stopped = match (&remote, listener.as_mut()) {
                (Some(worker), _) => worker.stopped(&j.name),
                (_, Some(child)) => child.try_wait()?.is_some(),
                _ => false,
            };
            if stopped || exited.is_some() {
                ensure!(
                    exited.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(30),
                    "The build process stopped before GitHub confirmed the result. Review the run before trying again."
                );
                if !cancelled {
                    self.step(j, "confirming")?;
                }
            } else if !cancelled {
                let active_status = queued_record
                    .as_ref()
                    .and_then(|r| r["status"].as_str())
                    .or_else(|| run["status"].as_str())
                    .unwrap_or("queued");
                if active_status == "in_progress"
                    && refreshed
                        .is_none_or(|last: Instant| last.elapsed() >= Duration::from_secs(8))
                {
                    if let Ok(step) = self.gh.progress(j).await {
                        j.step_name = step.active;
                    }
                    refreshed = Some(Instant::now());
                }
                let next_stage = if active_status == "in_progress" {
                    "running"
                } else {
                    "queued"
                };
                if let Some(worker) = &remote {
                    let display = if next_stage == "running" {
                        "Running"
                    } else {
                        "Connecting"
                    };
                    if last_activity_stage != Some(display) {
                        worker
                            .send_activity(Some(j.worker_activity(display)))
                            .await;
                        last_activity_stage = Some(display);
                    }
                }
                self.step(j, next_stage)?;
            }
            tokio::select! {_=sleep(Duration::from_secs(3))=>{},_=stop.changed()=>{}}
        }
    }
    // False means we lost contact. A rejection from an online worker is
    // a different failure and needs review instead of an automatic retry.
    async fn dispose_guest(&self, job: &Job) -> Result<bool> {
        if let Some(id) = job.worker_id {
            let worker = self.paired(id)?;
            for _ in 0..45 {
                if let Ok(current) = worker.assignment() {
                    return match current
                        .request(link::Command::Dispose(job.name.clone()))
                        .await
                    {
                        Ok(()) => Ok(true),
                        Err(_) if !current.connected() => Ok(false),
                        Err(error) => Err(error),
                    };
                }
                sleep(Duration::from_secs(1)).await;
            }
            return Ok(false);
        }
        machine::dispose(&job.name).await?;
        Ok(true)
    }
    async fn finish(&self, job: &mut Job) -> Result<()> {
        job.cleanup_help = None;
        // We persist "preparing" before creating a guest. A failed access
        // check before that point cannot have left a guest or runner behind.
        if job.stage == "checking" && job.run_id.is_none() && job.runner_id.is_none() {
            job.no_cleanup = true;
            job.cleanup = "clean".into();
            job.stage = "finished".into();
            return self.save_finished(job).await;
        }
        // Persist the first cleanup attempt so time spent waiting for a lost
        // worker or restarting the manager is included after recovery.
        job.cleanup_started.get_or_insert_with(now);
        job.finished = None;
        job.cleanup = "pending".into();
        // A failed progress write must never strand a guest or its registration.
        if let Err(e) = self.step(job, "cleaning") {
            eprintln!("Could not save cleanup progress: {e}");
        }
        if let Some(id) = job.worker_id
            && let Ok(worker) = self.paired(id)
            && let Ok(current) = worker.assignment()
        {
            current
                .send_activity(Some(job.worker_activity("Cleaning up")))
                .await;
        }
        // The guest and the GitHub registration have separate lifetimes.
        // Keep the slot reserved until both operations have completed.
        let registration = job.clone();
        let dispose = async {
            let removed = self.dispose_guest(job).await?;
            if removed && let Err(e) = self.step(job, "releasing") {
                eprintln!("Could not save cleanup progress: {e}");
            }
            Ok::<_, anyhow::Error>(removed)
        };
        let (guest, runner) = tokio::join!(dispose, self.gh.remove(&registration));
        if let Err(error) = &runner {
            job.cleanup_help = Some(github::Issue::warning(
                error,
                "GitHub hasn’t confirmed runner removal. Check GitHub access and runner status.",
            ));
        }
        match (guest, runner) {
            (Ok(true), Ok(())) => {
                job.cleanup = "clean".into();
                job.stage = "finished".into();
            }
            (Ok(false), Ok(())) => {
                job.cleanup = "blocked".into();
                job.stage = "reconnect".into();
            }
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("Cleanup failed: {e}");
                job.cleanup = "blocked".into();
                job.stage = "attention".into();
            }
        }
        self.save_finished(job).await
    }
    async fn save_finished(&self, job: &mut Job) -> Result<()> {
        let finished = now();
        job.finished = Some(finished);
        if job.cleanup == "clean" {
            job.cleanup_seconds = job
                .cleanup_started
                .and_then(|start| finished.checked_sub(start));
        }
        // Retry only the final write. Keep the slot until the result is durable.
        while let Err(error) = self.save(job) {
            if !self.serving {
                return Err(error.context("Could not save the result. Check disk space and write access, then run recovery."));
            }
            {
                let mut active = self.active.lock().unwrap();
                let Some(entry) = active
                    .get_mut(&job.worker_id)
                    .filter(|r| r.job == job.name && r.project_key == self.storage_key())
                else {
                    return Err(error);
                };
                if !entry.saving {
                    eprintln!("Could not save the result, retrying: {error}");
                }
                entry.saving = true;
            }
            sleep(Duration::from_secs(3)).await;
        }
        Ok(())
    }
    // The dispatch can reach GitHub before the manager sees its reply.
    // Read only, allowing a short delay for GitHub to list the new request.
    // Persist the verified ID before attempting cancellation.
    async fn recover_dispatch(&self, job: &mut Job) -> Result<()> {
        if job.run_id.is_some() || job.stage != "dispatching" || job.queued_job.is_some() {
            return Ok(());
        }
        for attempt in 0..3 {
            if attempt > 0 {
                sleep(Duration::from_secs(2)).await;
            }
            if let Some(run) = self.gh.run(job).await? {
                job.run_id = Some(run["id"].as_u64().context("Missing recovery ID")?);
                self.save(job)?;
                return Ok(());
            }
        }
        job.detail = Some(
            "Check GitHub for the original request. GitterUp could not confirm cancellation."
                .into(),
        );
        Ok(())
    }

    async fn cancel_failed_check(&self, job: &mut Job) -> Result<()> {
        self.recover_dispatch(job).await?;
        if job.run_id.is_some() {
            self.gh.cancel_after_error(job).await?;
        } else if job.stage == "dispatching" {
            bail!("GitHub has not confirmed the original request");
        }
        Ok(())
    }

    async fn drive(&self, mut j: Job, stop: tokio::sync::watch::Receiver<bool>) -> Result<Job> {
        if let Err(e) = self.execute(&mut j, stop).await {
            eprintln!("Check stopped: {e}");
            j.detail = Some(e.to_string());
            if let Err(error) = self.cancel_failed_check(&mut j).await {
                eprintln!("Could not confirm cancellation: {error}");
                j.detail = Some(format!(
                    "{e} Check the run on GitHub. Cancellation could not be confirmed."
                ));
            }
            j.result = Some("error".into());
        }
        let result = self.finish(&mut j).await;
        self.release(&j);
        result?;
        eprintln!(
            "{}  {} / {}",
            j.name,
            j.result.as_deref().unwrap_or("unknown"),
            j.cleanup
        );
        Ok(j)
    }
    // A step observed during execution may have succeeded before a later failure.
    // Use only the final verified assignment for the result, including after restart.
    async fn record_result(&self, job: &mut Job, conclusion: Option<&str>) {
        job.execution_seconds = None;
        job.github_wait = None;
        job.step_name = None;
        job.failed_job = None;
        job.result = Some(conclusion.unwrap_or("unknown").into());
        let required = matches!(conclusion, Some("success" | "failure"));
        if required || job.runner_id.is_some() {
            match self.gh.progress(job).await {
                Ok(progress) => {
                    job.execution_seconds = progress.execution_seconds;
                    job.github_wait = progress.github_wait;
                    if conclusion == Some("failure") {
                        job.step_name = progress.failed;
                        job.failed_job = progress.id;
                    }
                }
                // A cancellation can finish before a computer accepts the job.
                Err(_) if !required => (),
                Err(_) => {
                    job.result = Some("error".into());
                    job.detail = Some(
                        "Could not verify which computer ran this check. Review the run on GitHub."
                            .into(),
                    );
                }
            }
        }
    }
    async fn reconcile(&self, j: &mut Job) -> Result<()> {
        ensure!(j.project == self.project, "Project mismatch");
        if j.result.is_none() {
            self.recover_dispatch(j).await?;
            if j.run_id.is_some()
                && let Some(run) = self.gh.run(j).await?
            {
                let id = run["id"].as_u64().context("Missing recovery ID")?;
                j.run_id = Some(id);
                if run["status"] != "completed" {
                    if j.queued_job.is_none() || self.gh.progress(j).await.is_ok() {
                        self.gh.cancel(id).await?;
                        // Give an attached listener time to acknowledge the cancellation
                        // before destroying its guest. Cleanup also handles a lost listener.
                        for _ in 0..5 {
                            sleep(Duration::from_secs(2)).await;
                            if !matches!(self.gh.run(j).await,Ok(Some(update)) if update["status"]!="completed")
                            {
                                break;
                            }
                        }
                    }
                } else {
                    self.record_result(j, run["conclusion"].as_str()).await;
                }
            }
            j.result.get_or_insert("interrupted".into());
        }
        self.finish(j).await?;
        Ok(())
    }
    async fn recover_one(&self, mut job: Job) -> Result<()> {
        if let Err(error) = self.reconcile(&mut job).await {
            // Preserve the original stage for a later lookup by dispatch title.
            job.cleanup = "blocked".into();
            job.finished = Some(now());
            self.save(&job)?;
            return Err(error);
        }
        ensure!(job.cleanup == "clean", "Cleanup needs attention");
        Ok(())
    }
    fn start_recovery(&self, name: &str) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        let job = self
            .jobs()?
            .into_iter()
            .find(|j| j.name == name && j.cleanup != "clean")
            .context("No unfinished check for this project")?;
        ensure!(
            !active.contains_key(&job.worker_id),
            "This computer is already working"
        );
        self.reserve_recovery(job, &mut active);
        Ok(())
    }

    // Retry only the lost connection case. Hold the same lock as manual
    // recovery from the database read through reserving the worker.
    fn resume_cleanup(&self) -> Result<()> {
        use rusqlite::OptionalExtension;
        let mut active = self.active.lock().unwrap();
        for worker in self.computers.workers() {
            if active.contains_key(&Some(worker.id)) || !worker.online() {
                continue;
            }
            // Match the unfinished-jobs index so idle checks skip completed history.
            let body: Option<String> = self
                .db
                .lock()
                .unwrap()
                .query_row(
                    "SELECT body FROM jobs WHERE project=?1
             AND json_extract(body,'$.cleanup') IS NOT 'clean'
             AND json_extract(body,'$.cleanup')='blocked'
             AND json_extract(body,'$.stage')='reconnect'
             AND json_extract(body,'$.worker_id')=?2 LIMIT 1",
                    rusqlite::params![self.storage_key(), worker.id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(body) = body {
                let job: Job = serde_json::from_str(&body)?;
                ensure!(
                    job.result.is_some(),
                    "Cannot resume cleanup without the original result"
                );
                self.reserve_recovery(job, &mut active);
            }
        }
        Ok(())
    }
    fn reserve_recovery(&self, job: Job, active: &mut HashMap<Option<Uuid>, Reservation>) {
        active.insert(
            job.worker_id,
            Reservation {
                saving: false,
                job: job.name.clone(),
                project_key: self.storage_key(),
                stop: None,
            },
        );
        let manager = self.clone();
        tokio::spawn(async move {
            let result = manager.recover_one(job.clone()).await;
            manager.release(&job);
            if let Err(error) = result {
                eprintln!("Cleanup needs attention: {error}")
            }
        });
    }
    async fn recover(&self) -> Result<()> {
        let mut failed = false;
        for j in self.jobs()?.into_iter().filter(|j| j.cleanup != "clean") {
            if let Err(error) = self.recover_one(j).await {
                eprintln!("Cleanup needs attention: {error}");
                failed = true;
            }
        }
        ensure!(!failed, "Cleanup needs attention");
        Ok(())
    }
}

fn service_permit(dir: &std::path::Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("upgrade.lock"))?;
    file.try_lock_shared()
        .context("GitterUp is updating. Try again in a moment.")?;
    Ok(file)
}

fn service_ready(dir: &std::path::Path, role: &str) -> Result<()> {
    let tmp = dir.join(format!("ready-{}", Uuid::new_v4()));
    std::fs::write(&tmp, format!("{role} {}", std::process::id()))?;
    std::fs::rename(tmp, dir.join("service.ready"))?;
    Ok(())
}

fn database(path: &std::path::Path) -> Result<Arc<Mutex<Connection>>> {
    let db = Connection::open(path)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS waiting(project TEXT PRIMARY KEY, body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS manual_workers(project TEXT, primary_id TEXT, worker TEXT, PRIMARY KEY(project,worker));
        CREATE TABLE IF NOT EXISTS disabled_projects(project TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS paused(computer TEXT PRIMARY KEY);CREATE TABLE IF NOT EXISTS watches(project TEXT PRIMARY KEY, body TEXT NOT NULL);CREATE TABLE IF NOT EXISTS jobs(name TEXT PRIMARY KEY, project TEXT NOT NULL, body TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS jobs_by_project ON jobs(project);
        CREATE INDEX IF NOT EXISTS jobs_latest_project ON jobs(project)
            WHERE json_extract(body,'$.scenario')='project' AND json_extract(body,'$.finished') IS NOT NULL;
        CREATE INDEX IF NOT EXISTS jobs_unfinished ON jobs(project) WHERE json_extract(body,'$.cleanup') IS NOT 'clean';")?;
    // Carry forward only explicitly saved worker choices from older versions.
    // A dormant project never inherits a newly paired computer.
    if !db.table_exists(None, "project_computers")? {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS project_computers(
        project TEXT PRIMARY KEY,local INTEGER NOT NULL,worker TEXT);
        INSERT OR IGNORE INTO project_computers SELECT project,1,json_extract(body,'$.worker')
        FROM watches WHERE json_extract(body,'$.worker') IS NOT NULL;
        INSERT OR IGNORE INTO project_computers SELECT project,1,json_extract(body,'$.worker')
        FROM waiting WHERE json_extract(body,'$.worker') IS NOT NULL;",
        )?;
        tx.commit()?;
    }
    Ok(Arc::new(Mutex::new(db)))
}

#[tokio::main]
async fn main() -> Result<()> {
    let opts = Options::parse();
    if matches!(
        opts.command,
        Action::Agent | Action::Serve { .. } | Action::Run { live: false, .. }
    ) {
        software::capture();
    }
    let root = opts
        .data
        .or_else(|| dirs::data_local_dir().map(|p| p.join("gitterup")))
        .context("Choose a data directory")?;
    if matches!(
        opts.command,
        Action::Run { live: true, .. } | Action::Queue { .. }
    ) {
        let selected = opts.selected.as_deref();
        ensure!(
            opts.project.is_empty()
                || selected.is_none_or(|name| opts.project.split(',').any(|p| p.trim() == name)),
            "The selected project must match the configured project list."
        );
        let project = selected.or_else(|| {
            (!opts.project.is_empty() && !opts.project.contains(',')).then_some(opts.project.trim())
        });
        match opts.command {
            Action::Queue { action } => return live::queue::run(&root, project, action).await,
            Action::Run {
                scenario, ref on, ..
            } => return live::run::submit(&root, project, scenario, on.as_deref()).await,
            _ => unreachable!(),
        }
    }
    if let Action::Report { days, json } = opts.command {
        return live::report(&root, opts.selected.as_deref(), days, json).await;
    }
    if let Action::Alerts { check } = opts.command {
        let found = live::alerts(&root, opts.selected.as_deref()).await?;
        if check && found {
            std::process::exit(3);
        }
        return Ok(());
    }
    if let Action::Repos { action } = opts.command {
        return live::repos::run(&root, opts.selected.as_deref(), action).await;
    }
    if let Action::Machines { action } = opts.command {
        return live::machines::run(&root, opts.selected.as_deref(), action).await;
    }
    if matches!(opts.command, Action::Status { live: true }) {
        return live::show(&root, opts.selected.as_deref()).await;
    }
    if matches!(opts.command, Action::Discover) {
        let managers = link::pairing::discover_all().await?;
        let hostname = link::pairing::local_hostname();
        println!(
            "{}",
            serde_json::json!({"managers": managers, "hostname": hostname})
        );
        return Ok(());
    }
    if matches!(opts.command, Action::GhOrgs) {
        let orgs = setup::local_gh_orgs().await;
        println!("{}", serde_json::json!({"orgs": orgs}));
        return Ok(());
    }
    if let Action::CheckOrg { name } = opts.command {
        let exists = setup::check_github_org(&name).await?;
        ensure!(
            exists,
            "GitHub organization “{name}” was not found. Check the spelling and try again."
        );
        return Ok(());
    }
    if matches!(
        opts.command,
        Action::Preflight {
            resources: true,
            ..
        }
    ) {
        return preflight::resources().await;
    }
    std::fs::create_dir_all(&root)?;
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    mac_lima::select(&root)?;
    if let Action::Image { action } = opts.command {
        return images::run(&root, &opts.image, action, None).await;
    }
    if matches!(opts.command, Action::Worker) {
        return machine::one_job(&images::selected(&root, &opts.image)?).await;
    }
    if let Action::PrepareMacos { force } = opts.command {
        return preflight::prepare_macos(force).await;
    }
    if matches!(
        opts.command,
        Action::Preflight {
            prepare: false,
            cleanup: false,
            ..
        }
    ) {
        return preflight::run(&root, false).await;
    }
    if let Action::Connect { org, add: true, .. } = opts.command {
        ensure!(
            connection::compose_storage(),
            "Use the Compose setup service to add an organization."
        );
        return setup::connect(root, org, false, true).await;
    }
    let status = matches!(opts.command, Action::Status { .. });
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("manager.lock"))?;
    if !status {
        fs2::FileExt::try_lock_exclusive(&lock).context("Another manager is already running")?;
    }
    match opts.command {
        Action::Init => return preflight::initialize(&root).await,
        Action::Preflight { cleanup: true, .. } => return preflight::cleanup(&root).await,
        Action::Preflight { prepare, .. } => return preflight::run(&root, prepare).await,
        Action::Invite { listen, name } => return link::invite(&root, listen, name),
        Action::Enroll => return link::pairing::from_input(&root).await,
        Action::Join => return link::join(&root).await,
        Action::Agent => return link::agent(&root, &opts.image).await,
        _ => (),
    }
    if let Action::Connect { org, desktop, .. } = opts.command {
        return setup::connect(root, org, desktop, false).await;
    }
    let published = if matches!(
        opts.command,
        Action::Serve {
            container: true,
            ..
        }
    ) {
        ensure!(
            std::path::Path::new("/.dockerenv").exists(),
            "Use the supplied Docker Compose stack"
        );
        let ip = std::env::var("GITTERUP_WORKER_IP")?.parse()?;
        Some(link::pairing::published_address(ip)?)
    } else {
        None
    };
    if connection::compose_storage() && published.is_some() {
        ensure!(
            opts.project.is_empty(),
            "Use the saved GitHub App selection with this stack"
        );
        ensure!(
            root.join("project.json").is_file(),
            "Run the Compose setup service before starting the manager"
        );
    }
    let allow_add = opts.project.is_empty()
        && opts.selected.is_none()
        && (cfg!(target_os = "macos") || (published.is_some() && connection::compose_storage()));
    let mut projects = if opts.project.is_empty() {
        organizations::projects(&root)?
    } else {
        let token = if status {
            "offline".to_owned()
        } else if published.is_some() {
            let key = std::fs::read_to_string("/run/secrets/github")?;
            ensure!(!key.trim().is_empty(), "Missing GitHub credential");
            key.trim().to_owned()
        } else {
            match std::env::var("GITTERUP_GH_USER") {
                Ok(user) => {
                    let out = std::process::Command::new("gh")
                        .args(["auth", "token", "--user", &user])
                        .env_remove("GH_TOKEN")
                        .env_remove("GITHUB_TOKEN")
                        .output()?;
                    ensure!(
                        out.status.success(),
                        "Sign in to the selected GitHub account first"
                    );
                    String::from_utf8(out.stdout)?.trim().into()
                }
                Err(_) => std::env::var("GH_TOKEN").context("A GitHub credential is required")?,
            }
        };
        opts.project
            .split(',')
            .map(|name| Ok((name.to_owned(), Github::new(name, token.clone())?)))
            .collect::<Result<Vec<_>>>()?
    };
    if let Some(name) = opts.selected {
        projects.retain(|(project, _)| project == &name);
        ensure!(!projects.is_empty(), "Choose a connected project");
    }
    projects.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    ensure!(
        projects
            .windows(2)
            .all(|w| !w[0].0.eq_ignore_ascii_case(&w[1].0)),
        "Duplicate project"
    );
    ensure!(
        projects.len() == 1 || matches!(opts.command, Action::Serve { .. } | Action::Recover),
        "Choose one project with --selected owner/project before this command"
    );
    let (project, gh) = projects.remove(0);
    let computers = if matches!(
        opts.command,
        Action::Serve { .. } | Action::Recover | Action::Run { .. }
    ) {
        link::pairing::Computers::restore(root.clone(), published).await?
    } else {
        link::pairing::Computers::new(root.clone(), None, published)
    };
    let m = Manager {
        serving: matches!(opts.command, Action::Serve { .. }),
        service_root: matches!(opts.command, Action::Serve { desktop: true, .. })
            .then(|| root.clone()),
        manager_only: published.is_some()
            || matches!(
                opts.command,
                Action::Serve {
                    manager_only: true,
                    ..
                }
            ),
        computers,
        db: database(&root.join("jobs.sqlite"))?,
        gh,
        project,
        image: opts.image,
        active: Default::default(),
        scans: Default::default(),
    };
    let mut managers = vec![m.clone()];
    managers.extend(projects.into_iter().map(|(project, gh)| Manager {
        project,
        gh,
        ..m.clone()
    }));
    match opts.command {
        Action::Preflight { .. }
        | Action::Invite { .. }
        | Action::Join
        | Action::Enroll
        | Action::Discover
        | Action::GhOrgs
        | Action::CheckOrg { .. }
        | Action::Agent
        | Action::Connect { .. }
        | Action::Image { .. }
        | Action::PrepareMacos { .. }
        | Action::Init
        | Action::Report { .. }
        | Action::Alerts { .. }
        | Action::Repos { .. }
        | Action::Queue { .. }
        | Action::Machines { .. }
        | Action::Worker => unreachable!(),
        Action::Recover => {
            for manager in managers {
                manager.recover().await?
            }
        }
        Action::Status { .. } => println!("{}", serde_json::to_string_pretty(&m.jobs()?)?),
        Action::Doctor => {
            machine::ready(&m.current_image()?).await?;
            m.gh.inspect(Scenario::Check).await?;
            println!("Ready for a private Linux machine check.");
        }
        Action::Run { scenario, .. } => {
            m.recover().await?;
            let (j, s) = m.start(scenario, false)?;
            let name = j.name.clone();
            let cancel = m.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                let _ = cancel.cancel(&name);
            });
            let result = m.drive(j, s).await?;
            println!("{}", serde_json::to_string(&result)?);
            if result.result.as_deref() != Some("success") || result.cleanup != "clean" {
                bail!("Check did not pass")
            }
        }
        Action::Serve {
            port,
            desktop,
            container,
            ..
        } => {
            for manager in &managers {
                for job in manager.jobs()?.iter().filter(|j| j.cleanup != "clean") {
                    manager.start_recovery(&job.name)?;
                }
            }
            server::serve(
                managers,
                port,
                container,
                (desktop || container).then(|| root.join("dashboard.url")),
                allow_add.then_some(root),
            )
            .await?
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Create an isolated, in-memory manager for tests. Panics if the test database cannot open.
    pub(super) fn fixture() -> Manager {
        Manager {
            serving: false,
            service_root: None,
            manager_only: false,
            computers: Default::default(),
            db: database(std::path::Path::new(":memory:")).unwrap(),
            gh: Github::new("example/project", "unused".to_owned()).unwrap(),
            project: "example/project".into(),
            image: "test-image".into(),
            active: Default::default(),
            scans: Default::default(),
        }
    }

    // Explicit live trial only. Use an authorized private test project with
    // the machine check. The workflow queues once without a matching runner.
    #[tokio::test]
    #[ignore = "dispatches and cancels a real GitHub machine check"]
    async fn live_recover_missing_reply() -> Result<()> {
        let project = std::env::var("GITTERUP_PROJECT")?;
        let token = std::env::var("GH_TOKEN")?;
        let root = std::env::temp_dir().join(format!("gu-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir(&root)?;
        let reopen = || -> Result<Manager> {
            Ok(Manager {
                project: project.clone(),
                gh: Github::new(&project, token.clone())?,
                db: database(&root.join("jobs.sqlite"))?,
                ..fixture()
            })
        };
        let before = reopen()?;
        let mut job = Job::new(&project, Scenario::Check);
        let (branch, sha, _) = before.gh.inspect(job.scenario).await?;
        job.sha = sha;
        job.stage = "dispatching".into();
        before.save(&job)?;
        eprintln!("Trial {} at {}", job.name, root.display());
        // Model a stop immediately after GitHub accepts the request. Leave
        // only the persisted pre-dispatch record for the new manager.
        before.gh.dispatch(&job, &branch).await?;
        drop(before);
        let after = reopen()?;
        assert!(after.jobs()?[0].run_id.is_none());
        after.recover().await?;
        after.recover().await?;
        let jobs = after.jobs()?;
        assert_eq!(jobs.len(), 1);
        let saved = &jobs[0];
        assert_eq!(saved.name, job.name);
        assert_eq!(saved.cleanup, "clean");
        assert_eq!(saved.result.as_deref(), Some("interrupted"));
        assert!(saved.runner_id.is_none());
        let id = saved.run_id.context("Missing recovered request")?;
        for _ in 0..30 {
            let run = after.gh.run(saved).await?.context("Missing GitHub run")?;
            if run["status"] == "completed" {
                assert_eq!(run["conclusion"], "cancelled");
                eprintln!("Verified cancellation of {id}");
                drop(after);
                std::fs::remove_dir_all(root)?;
                return Ok(());
            }
            sleep(Duration::from_secs(2)).await;
        }
        bail!("Check cancellation on GitHub for run {id}")
    }

    #[tokio::test]
    async fn lost_dispatch_reply_finds_original_ticket_without_resubmitting() {
        use axum::{
            Json, Router,
            extract::Query,
            routing::{get, post},
        };
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut manager = fixture();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let mut job = Job::new(&manager.project, Scenario::Project);
        job.stage = "dispatching".into();
        job.sha = "abc".into();
        manager.save(&job).unwrap();
        let ticket = json!({"id":78,"display_title":format!("GitterUp {}",job.name),
            "run_attempt":1,"head_sha":"abc","event":"workflow_dispatch",
            "path":".github/workflows/gitterup-project.yml","status":"queued"});
        let listed = ticket.clone();
        let writes = Arc::new(AtomicUsize::new(0));
        let requests = writes.clone();
        let stops = Arc::new(AtomicUsize::new(0));
        let cancellations = stops.clone();
        let reads = Arc::new(AtomicUsize::new(0));
        let lookups = reads.clone();
        let routes = Router::new()
            .route(
                "/actions/workflows/gitterup-project.yml/dispatches",
                post(move || {
                    requests.fetch_add(1, Ordering::SeqCst);
                    async { "incomplete response" }
                }),
            )
            .route(
                "/actions/workflows/gitterup-project.yml/runs",
                get(move |Query(params): Query<HashMap<String, String>>| {
                    let rows = if lookups.fetch_add(1, Ordering::SeqCst) == 0 {
                        vec![]
                    } else if params["page"] == "1" {
                        vec![json!({"display_title":"another request"}); 100]
                    } else {
                        vec![listed.clone()]
                    };
                    async move { Json(json!({"workflow_runs":rows})) }
                }),
            )
            .route("/actions/runs/78", get(move || async move { Json(ticket) }))
            .route(
                "/actions/runs/78/cancel",
                post(move || {
                    cancellations.fetch_add(1, Ordering::SeqCst);
                    async { axum::http::StatusCode::NO_CONTENT }
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        assert!(manager.gh.dispatch(&job, "main").await.is_err());
        manager.cancel_failed_check(&mut job).await.unwrap();
        let saved = manager.jobs().unwrap().remove(0);
        assert_eq!(saved.run_id, Some(78));
        assert!(saved.result.is_none());
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        assert_eq!(stops.load(Ordering::SeqCst), 1);

        // After a restart, an identical ticket on a different commit must
        // never cause cancellation or be written as the original request.
        job.run_id = None;
        job.sha = "changed".into();
        manager.save(&job).unwrap();
        assert!(manager.recover_one(job).await.is_err());
        let blocked = manager.jobs().unwrap().remove(0);
        assert_eq!(blocked.cleanup, "blocked");
        assert_eq!(blocked.run_id, None);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        server.abort();
    }

    #[tokio::test]
    async fn unverified_result_cannot_blame_a_previous_step() {
        let m = fixture();
        for conclusion in ["success", "failure"] {
            let mut job = Job::new(&m.project, Scenario::Project);
            job.execution_seconds = Some(42);
            job.step_name = Some("Read this revision".into());
            // Without a run ID the assignment cannot be verified. No network needed.
            m.record_result(&mut job, Some(conclusion)).await;
            assert_eq!(job.result.as_deref(), Some("error"));
            assert!(job.detail.unwrap().contains("verify"));
            assert!(job.execution_seconds.is_none());
            assert!(job.step_name.is_none() && job.failed_job.is_none());
        }
    }

    #[test]
    fn update_blocks_new_reservations_until_restarted() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut m = fixture();
        m.service_root = Some(dir.clone());
        let permit = service_permit(&dir).unwrap();
        let update = std::fs::File::open(dir.join("upgrade.lock")).unwrap();
        assert!(update.try_lock().is_err());
        drop(permit);
        update.try_lock().unwrap();
        assert!(m.start(Scenario::Check, false).is_err());
        assert!(m.jobs().unwrap().is_empty());
        drop(update);
        assert!(m.start(Scenario::Check, false).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn manager_only_rejects_local_work() {
        let mut m = fixture();
        m.manager_only = true;
        assert!(m.reserve(Scenario::Check, Target::Local, None).is_err());
        assert!(m.set_paused("local", true).is_err());
        assert!(
            m.enable(Target::Local, crate::watch::Trigger::Changes)
                .await
                .unwrap_err()
                .to_string()
                .contains("paired")
        );
        assert!(m.jobs().unwrap().is_empty());
    }

    #[test]
    fn pause_drains_and_applies_to_every_project() {
        let m = fixture();
        let (mut j, stop) = m.start(Scenario::Check, false).unwrap();
        m.set_paused("local", true).unwrap();
        assert!(!*stop.borrow());
        assert!(m.set_paused("missing", true).is_err());
        assert!(!m.is_paused(Some(Uuid::new_v4())).unwrap());
        j.cleanup = "clean".into();
        m.save(&j).unwrap();
        m.release(&j);
        let mut other = m.clone();
        other.project = "example/other".into();
        assert!(other.start(Scenario::Check, false).is_err());
        assert!(other.jobs().unwrap().is_empty());
        other.set_paused("local", false).unwrap();
        assert!(m.start(Scenario::Check, false).is_ok());
    }

    #[test]
    fn ownership_and_exclusion() {
        let m = fixture();
        let (j, rx) = m.start(Scenario::Check, false).unwrap();
        assert!(m.start(Scenario::Check, false).is_err());
        assert!(m.cancel("other").is_err());
        let mut other = m.clone();
        other.project = "example/other".into();
        assert!(other.cancel(&j.name).is_err());
        assert!(!*rx.borrow());
        m.cancel(&j.name).unwrap();
        assert!(*rx.borrow());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cleanup_time_includes_recovery_only_when_verified() {
        let m = fixture();
        let mut job = Job::new(&m.project, Scenario::Check);
        job.cleanup_started = Some(now() - 30);
        job.cleanup = "blocked".into();
        m.save_finished(&mut job).await.unwrap();
        let mut restored = m.jobs().unwrap().remove(0);
        assert_eq!(restored.cleanup_seconds, None);
        restored.cleanup = "clean".into();
        m.save_finished(&mut restored).await.unwrap();
        assert!(restored.cleanup_seconds.unwrap() >= 30);
        restored.cleanup_started = Some(u64::MAX);
        m.save_finished(&mut restored).await.unwrap();
        assert_eq!(restored.cleanup_seconds, None);
    }

    #[test]
    fn incomplete_cleanup_prevents_reuse() {
        let m = fixture();
        let mut j = Job::new(&m.project, Scenario::Check);
        j.result = Some("success".into());
        j.cleanup = "blocked".into();
        m.save(&j).unwrap();
        assert!(m.start(Scenario::Check, false).is_err());
        j.cleanup = "clean".into();
        m.save(&j).unwrap();
        assert!(m.start(Scenario::Check, false).is_ok());
        assert_eq!(m.jobs().unwrap().len(), 2);
    }

    #[test]
    fn project_history_is_separate() {
        let m = fixture();
        let j = Job::new("example/other", Scenario::Check);
        m.save(&j).unwrap();
        assert!(m.jobs().unwrap().is_empty());
        assert!(m.start(Scenario::Check, false).is_err());
    }
}
