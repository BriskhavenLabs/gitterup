//! Watch one explicitly enabled project's default branch. Collapse multiple updates
//! into the newest available revision and remember each claim across restarts.
mod scheduler;
use crate::{Job, Manager, Scenario, Target, github::Issue};
use anyhow::{Context, Result, ensure};
use rusqlite::OptionalExtension;
pub(crate) use scheduler::monitor;
use scheduler::{Candidate, Scan};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc, time::Instant};
use uuid::Uuid;

// One successful lookup per project in this manager process. Keep idle polling
// off disk and start with a blank status each time the manager restarts.
pub(crate) type Scans = Arc<std::sync::Mutex<HashMap<String, (Uuid, u64)>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Changes,
    FirstAndChanges,
    Queue,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Watch {
    #[serde(default)]
    queue: bool,
    // Older schedules already have a baseline. Never start a job on upgrade.
    #[serde(default)]
    first_pending: bool,
    #[serde(default)]
    either: bool,
    /// When true, route queued jobs across all paired computers (and local when allowed)
    /// filtered by matching guest OS and processor architecture.
    #[serde(default)]
    fleet: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extras: Vec<Uuid>,
    version: Uuid,
    repo: u64,
    branch: String,
    worker: Option<Uuid>,
    computer: String,
    sha: String,
    warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_run: Option<u64>,
}
impl Watch {
    pub(crate) fn is_fleet(&self) -> bool {
        self.fleet
    }

    pub(crate) fn version_matches(&self, version: Uuid) -> bool {
        self.version == version
    }

    fn allows(&self, worker: Option<Uuid>) -> bool {
        self.fleet
            || self.worker == worker
            || worker.is_some_and(|id| self.extras.contains(&id))
            || (self.either && self.worker.is_some() && worker.is_none())
    }
}

// Prefer the least recently served organization, then its least recently
// served project. Only an accepted reservation consumes a turn.
#[derive(Default)]
struct Turns {
    tick: u64,
    owners: HashMap<String, u64>,
    projects: HashMap<String, u64>,
}
fn owner(project: &str) -> String {
    project.split_once('/').unwrap().0.to_ascii_lowercase()
}
impl Turns {
    // A reservation inserts its job and claims the request in one transaction.
    // Later status updates retain its row ID. Ignore immediate manual checks
    // and history belonging to any other GitHub authorization.
    fn restore(projects: &[Manager]) -> Result<Self> {
        let mut latest = Vec::new();
        for manager in projects {
            let db = manager.db.lock().unwrap();
            let mut query = db.prepare_cached(
                "SELECT rowid FROM jobs WHERE project=?1 AND
                (json_extract(body,'$.automatic')=1 OR json_extract(body,'$.waiting_id') IS NOT NULL)
                ORDER BY rowid DESC LIMIT 1")?;
            if let Some(id) = query
                .query_row([manager.storage_key()], |row| row.get::<_, i64>(0))
                .optional()?
            {
                latest.push((id, &manager.project));
            }
        }
        latest.sort_unstable();
        let mut turns = Self::default();
        for (_, project) in latest {
            turns.record(project)
        }
        Ok(turns)
    }

    fn priority(&self, project: &str) -> (u64, u64) {
        (
            self.owners.get(&owner(project)).copied().unwrap_or(0),
            self.projects.get(project).copied().unwrap_or(0),
        )
    }
    fn record(&mut self, project: &str) {
        self.tick += 1;
        self.owners.insert(owner(project), self.tick);
        self.projects.insert(project.to_owned(), self.tick);
    }
}

impl Manager {
    /// Read this project's opt-in or return None. Report unreadable settings.
    pub(crate) fn watch(&self) -> Result<Option<Watch>> {
        let json: Option<String> = self
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT body FROM watches WHERE project=?1",
                [self.storage_key()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.map(|s| serde_json::from_str(&s)).transpose()?)
    }
    fn write_watch(&self, w: &Watch) -> Result<()> {
        self.db.lock().unwrap().execute(
            "INSERT OR REPLACE INTO watches(project,body) VALUES(?1,?2)",
            rusqlite::params![self.storage_key(), serde_json::to_string(w)?],
        )?;
        Ok(())
    }
    /// Save the target and trigger. Only FirstAndChanges tests the initial code without a GitHub request.
    /// Return an error for an invalid workflow, existing watch or unauthorized target.
    /// A fixed worker must be online. A flexible watch keeps both approved identities
    /// and defers availability checks to each scheduling attempt.
    pub(crate) async fn enable(&self, target: Target, trigger: Trigger) -> Result<()> {
        self.enable_selection(target, trigger, Vec::new()).await
    }

    /// Authorize automatic checks on the displayed primary and extra workers.
    /// The trigger controls when work starts. Return an error if permissions,
    /// the selected workers or project checks cannot be verified.
    pub(crate) async fn enable_workers(
        &self,
        primary: Uuid,
        extras: Vec<Uuid>,
        trigger: Trigger,
    ) -> Result<()> {
        ensure!(!extras.is_empty(), "Choose at least one extra worker.");
        self.enable_selection(Target::Worker(primary), trigger, extras)
            .await
    }

    async fn enable_selection(
        &self,
        target: Target,
        trigger: Trigger,
        extras: Vec<Uuid>,
    ) -> Result<()> {
        let pool = !extras.is_empty();
        let verify = || -> Result<()> {
            self.require_checks()?;
            self.require_target(&target)?;
            if pool {
                ensure!(
                    matches!(target, Target::Worker(_)) && self.additional()? == extras,
                    "Allowed computers changed. Review automatic checks."
                );
            }
            Ok(())
        };
        ensure!(
            matches!(target, Target::Paired | Target::Worker(_)) || !self.manager_only,
            "Choose a paired computer"
        );
        verify()?;
        let (branch, sha, repo) = if trigger == Trigger::Queue {
            self.gh.private_head(None).await?
        } else {
            let head = self.gh.inspect(Scenario::Project).await?;
            self.gh.require_tests(&head.1).await?;
            head
        };
        let lock = self.active.lock().unwrap();
        verify()?;
        ensure!(
            self.watch()?.is_none(),
            "A check or automatic testing is already active"
        );
        let either = matches!(target, Target::Either(_));
        let (worker, computer) = if !matches!(target, Target::Local) {
            let w = self
                .allowed()?
                .worker
                .and_then(|id| self.computers.find(id))
                .filter(|w| pool || either || w.online())
                .context("Connect the selected computer first")?;
            if let Target::Either(id) = target {
                ensure!(
                    id == w.id,
                    "The paired computer changed. Review your choice."
                );
                (Some(id), format!("{} or this computer", w.name))
            } else if pool {
                let mut names = vec![w.name.clone()];
                for id in &extras {
                    names.push(self.paired(*id)?.name.clone());
                }
                (Some(w.id), names.join(" or "))
            } else {
                (Some(w.id), w.name.clone())
            }
        } else {
            (None, "This computer".into())
        };
        ensure!(
            pool || either || (!lock.contains_key(&worker) && !self.is_paused(worker)?),
            "Wait for the computer to finish or resume it before enabling checks"
        );
        self.write_watch(&Watch {
            queue: trigger == Trigger::Queue,
            first_pending: trigger == Trigger::FirstAndChanges,
            fleet: false,
            extras,
            either,
            version: Uuid::new_v4(),
            repo,
            branch,
            worker,
            computer,
            sha,
            warning: None,
            review_run: None,
        })
    }
    /// Enable automatic GitHub queue polling by default for a connected, enabled
    /// project without requiring a manual per-repo opt-in. Uses the shared fleet
    /// FIFO pool across all paired computers (and this computer when allowed),
    /// matching each queued job's requested OS and processor architecture.
    /// Upgrades earlier auto-queue watches to fleet mode. Returns true if created or upgraded.
    pub(crate) fn enable_default_queue(&self) -> Result<bool> {
        if self.checks_disabled()? {
            return Ok(false);
        }
        let Some(repo) = self.gh.repo_id() else {
            return Ok(false);
        };
        let allowed = self.allowed()?;
        let can_local = !self.manager_only && allowed.local;
        let workers = self.computers.workers();
        let primary = allowed
            .worker
            .and_then(|id| self.computers.find(id))
            .or_else(|| workers.first().cloned());
        if !can_local && primary.is_none() {
            return Ok(false);
        }
        let (worker, either, computer) = match (can_local, primary) {
            (true, Some(w)) => (
                Some(w.id),
                true,
                if workers.len() > 1 {
                    "Shared fleet pool".into()
                } else {
                    format!("{} or this computer", w.name)
                },
            ),
            (true, None) => (None, false, "This computer".into()),
            (false, Some(w)) => (
                Some(w.id),
                false,
                if workers.len() > 1 {
                    "Shared fleet pool".into()
                } else {
                    w.name
                },
            ),
            (false, None) => return Ok(false),
        };
        let _lock = self.active.lock().unwrap();
        if self.checks_disabled()? {
            return Ok(false);
        }
        if let Some(existing) = self.watch()? {
            let upgrade = existing.queue
                && existing.extras.is_empty()
                && (!existing.fleet
                    || (existing.worker.is_none() && !existing.either && worker.is_some()));
            if !upgrade {
                return Ok(false);
            }
        }
        self.write_watch(&Watch {
            queue: true,
            first_pending: false,
            fleet: true,
            extras: Vec::new(),
            either,
            version: Uuid::new_v4(),
            repo,
            branch: "main".into(),
            worker,
            computer,
            sha: String::new(),
            warning: None,
            review_run: None,
        })?;
        Ok(true)
    }

    /// Stop future checks for this project. Active jobs continue. Return persistence errors.
    pub(crate) fn disable(&self) -> Result<()> {
        let _guard = self.active.lock().unwrap();
        self.db
            .lock()
            .unwrap()
            .execute("DELETE FROM watches WHERE project=?1", [self.storage_key()])?;
        Ok(())
    }
    /// Return the last successful GitHub scan time in Unix seconds for the supplied
    /// setting, or None before the first scan. No disk access or errors.
    pub(crate) fn last_scan(&self, setting: &Watch) -> Option<u64> {
        self.scans
            .lock()
            .unwrap()
            .get(&self.storage_key())
            .filter(|(version, _)| *version == setting.version)
            .map(|(_, time)| *time)
    }

    fn report_scan(&self, version: Uuid, message: Option<&str>) -> Result<()> {
        self.save_scan(version, message, None)
    }

    // A skipped request is a successful GitHub read even when it needs
    // attention. Replace its link and explanation together on every scan.
    fn save_scan(
        &self,
        version: Uuid,
        message: Option<&str>,
        review_run: Option<u64>,
    ) -> Result<()> {
        let _lock = self.active.lock().unwrap();
        if let Some(mut w) = self.watch()?
            && w.version == version
        {
            if message.is_none() || review_run.is_some() {
                self.scans
                    .lock()
                    .unwrap()
                    .insert(self.storage_key(), (version, crate::now()));
            }
            if w.warning.as_deref() != message || w.review_run != review_run {
                w.review_run = review_run;
                w.warning = message.map(String::from);
                self.write_watch(&w)?;
            }
        }
        Ok(())
    }
    fn choose_available(&self, w: &Watch, local_ready: bool) -> Result<bool> {
        let id = w.worker.context("Choose a paired computer again.")?;
        let active = self.active.lock().unwrap();
        self.available_target(id, local_ready, &active)
    }

    /// Select a worker under the reservation lock for the given schedule version
    /// and primary identity. Return None when busy. Reject stale settings or revoked grants.
    pub(super) fn scheduled_worker(
        &self,
        primary: Uuid,
        version: Uuid,
        active: &HashMap<Option<Uuid>, crate::Reservation>,
    ) -> Result<Option<Uuid>> {
        let w = self
            .watch()?
            .context("Automatic checks have been turned off")?;
        ensure!(
            w.version == version && w.worker == Some(primary) && !w.extras.is_empty() && !w.either,
            "Automatic checks changed."
        );
        self.free_worker(primary, &w.extras, active)
    }

    /// Select a free, online, unpaused computer allowed by `w` whose guest OS and
    /// processor architecture satisfy `(os, arch)`. Prefers paired workers before the
    /// local computer. Returns `Ok(Some(Some(id)))` for a paired worker, `Ok(Some(None))`
    /// for local, or `Ok(None)` if no matching computer is currently free.
    pub(crate) fn pick_computer(
        &self,
        w: &Watch,
        os: crate::link::GuestOs,
        arch: Option<crate::link::Architecture>,
        local_os: &[crate::link::GuestOs],
        active: &HashMap<Option<Uuid>, crate::Reservation>,
    ) -> Result<Option<Option<Uuid>>> {
        let occupied = self.occupancy()?;
        let paused = self.paused()?;
        let is_free = |id: Option<Uuid>| {
            let key = crate::computer_key(id);
            !active.contains_key(&id) && !occupied.contains_key(&key) && !paused.contains(&key)
        };
        let worker_ids: Vec<Uuid> = if w.fleet {
            self.computers.workers().into_iter().map(|c| c.id).collect()
        } else {
            w.worker
                .into_iter()
                .chain(w.extras.iter().copied())
                .collect()
        };
        for id in worker_ids {
            if !is_free(Some(id)) {
                continue;
            }
            let Some(worker) = self.computers.find(id).filter(|c| c.online()) else {
                continue;
            };
            let matches = match worker.capacity() {
                Some(cap) => cap.available() && cap.matches(os, arch),
                None => {
                    os == crate::link::GuestOs::Linux
                        && arch.is_none_or(|wanted| wanted == crate::link::Architecture::Arm64)
                }
            };
            if matches {
                return Ok(Some(Some(id)));
            }
        }
        let local_allowed = if w.fleet {
            !self.manager_only && self.allowed()?.local
        } else {
            (w.worker.is_none() || w.either) && !self.manager_only
        };
        if local_allowed
            && is_free(None)
            && local_os.contains(&os)
            && arch.is_none_or(|wanted| wanted == crate::link::Architecture::native())
        {
            return Ok(Some(None));
        }
        Ok(None)
    }

    async fn poll(&self, w: Watch, scan: &mut Scan) -> Result<()> {
        let (remote, local_os) = if w.fleet {
            let occupied = self.occupancy()?;
            let paused = self.paused()?;
            let is_free = |id: Option<Uuid>| {
                let active = self.active.lock().unwrap();
                let key = crate::computer_key(id);
                !active.contains_key(&id) && !occupied.contains_key(&key) && !paused.contains(&key)
            };
            let local_allowed = !self.manager_only && self.allowed()?.local;
            let mut local_os = Vec::new();
            if local_allowed
                && is_free(None)
                && crate::link::Capacity::current(false).available()
            {
                let native = crate::link::GuestOs::native();
                if crate::machine::ready_for(native, &self.current_image()?)
                    .await
                    .is_ok()
                {
                    local_os.push(native);
                }
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                {
                    let mac_image = std::env::var("GITTERUP_MACOS_IMAGE")
                        .ok()
                        .filter(|v| !v.trim().is_empty())
                        .unwrap_or_else(|| crate::machine::MACOS_BASE_IMAGE.to_owned());
                    if crate::machine::ready_for(crate::link::GuestOs::Macos, &mac_image)
                        .await
                        .is_ok()
                    {
                        local_os.push(crate::link::GuestOs::Macos);
                    }
                }
            }
            let any_worker_free = self.computers.workers().into_iter().any(|worker| {
                is_free(Some(worker.id))
                    && worker.online()
                    && worker.capacity().is_none_or(|c| c.available())
            });
            if local_os.is_empty() && !any_worker_free {
                return Ok(());
            }
            (any_worker_free, local_os)
        } else {
            if let Err(error) = self.require_allowed(w.either || w.worker.is_none(), w.worker) {
                return self.report_scan(w.version, Some(&error.to_string()));
            }
            let pool = !w.extras.is_empty();
            if pool {
                let primary = w.worker.context("Choose a primary worker.")?;
                let ready = {
                    let active = self.active.lock().unwrap();
                    self.scheduled_worker(primary, w.version, &active)
                };
                match ready {
                    Ok(Some(_)) => (),
                    // Availability is displayed from current reports. A busy
                    // worker is normal and must not overwrite a GitHub warning.
                    Ok(None) => return Ok(()),
                    Err(error) => return self.report_scan(w.version, Some(&error.to_string())),
                }
            }
            if !pool && !w.either && self.is_paused(w.worker)? {
                return Ok(());
            }
            if !pool
                && !w.either
                && let Some(id) = w.worker
                && !self.computers.find(id).is_some_and(|x| x.online())
            {
                return self.report_scan(
                    w.version,
                    Some("Waiting for the selected computer to reconnect."),
                );
            }
            let local_ok = crate::link::Capacity::current(false).available();
            let remote = if w.either {
                match self.choose_available(&w, local_ok) {
                    Ok(paired) => paired,
                    Err(error) => return self.report_scan(w.version, Some(&error.to_string())),
                }
            } else {
                w.worker.is_some()
            };
            if remote && !pool {
                let capacity = w
                    .worker
                    .and_then(|id| self.computers.find(id))
                    .and_then(|x| x.capacity());
                if !capacity.is_some_and(|c| c.available()) {
                    return self.report_scan(w.version,Some("Waiting for the paired computer. Check that it is idle and has four cores and 15 GiB free on the build drive."));
                }
            } else if !remote && let Err(error) = crate::machine::ready(&self.current_image()?).await {
                return self.report_scan(w.version, Some(&error.to_string()));
            }
            let local_os = if !remote || (w.either && local_ok) {
                crate::link::Capacity::current(false).supported_oses()
            } else {
                Vec::new()
            };
            (remote, local_os)
        };
        // Only a GitHub request consumes the polling interval. A worker
        // can reconnect seconds after the manager starts.
        scan.requested = Some(Instant::now());
        if w.queue {
            let (_, _, repo) = match self.gh.private_head(Some(w.repo)).await {
                Ok(project) => project,
                Err(error) => {
                    return self.report_scan(
                        w.version,
                        Some(&Issue::warning(
                            &error,
                            "Couldn’t verify the project. Check GitHub access.",
                        )),
                    );
                }
            };
            if repo != w.repo {
                return self.report_scan(
                    w.version,
                    Some("The project changed. Review it before enabling checks again."),
                );
            }
            use crate::github::queue::Lookup;
            let ticket = match self
                .gh
                .queued(repo, |ticket| {
                    if self.claimed_job(ticket.job)? {
                        return Ok(false);
                    }
                    let active = self.active.lock().unwrap();
                    Ok(self
                        .pick_computer(&w, ticket.os, ticket.arch, &local_os, &active)?
                        .is_some())
                })
                .await
            {
                Ok(Lookup::Ready(ticket)) => ticket,
                Ok(Lookup::Empty) => return self.report_scan(w.version, None),
                Ok(Lookup::Review { run, reason }) => {
                    return self.save_scan(w.version, Some(reason), Some(run));
                }
                Err(error) => {
                    return self.report_scan(
                        w.version,
                        Some(&Issue::warning(
                            &error,
                            "Couldn’t check the GitHub queue. We’ll try again shortly.",
                        )),
                    );
                }
            };
            self.report_scan(w.version, None)?;
            scan.ready = Some(Candidate {
                remote,
                sha: ticket.sha.clone(),
                ticket: Some(ticket),
            });
            return Ok(());
        }
        let (branch, sha, repo) = match self.gh.inspect(Scenario::Project).await {
            Ok(project) => project,
            Err(error) => return self.report_scan(
                w.version,
                Some(&Issue::warning(
                    &error,
                    "Couldn’t verify the project. Check GitHub access and the project workflow.",
                )),
            ),
        };
        if repo != w.repo || branch != w.branch {
            return self.report_scan(w.version,Some("The project or its main branch changed. Review it before enabling checks again."));
        }
        if !w.first_pending && sha == w.sha {
            return self.report_scan(w.version, None);
        }
        // Check only actionable work. A failed read must leave both the baseline
        // and GitHub queue untouched so a later poll can recover.
        if let Err(error) = self.gh.require_tests(&sha).await {
            return self.report_scan(w.version, Some(&error.to_string()));
        }
        self.report_scan(w.version, None)?;
        scan.ready = Some(Candidate {
            remote,
            sha,
            ticket: None,
        });
        Ok(())
    }
    fn claimed_job(&self, job_id: u64) -> Result<bool> {
        Ok(self.db.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE json_extract(body,'$.queued_job')=?1)",
            [job_id],
            |row| row.get(0),
        )?)
    }
    /// Record a new automatic job and advance the matching setting in one transaction.
    /// The caller holds the job lock. Fail if the setting changed during polling.
    pub(crate) fn claim(&self, version: Uuid, sha: String, job: &mut Job) -> Result<()> {
        let mut w = self
            .watch()?
            .context("Automatic checks have been turned off")?;
        let pending = match (w.queue, job.run_id, job.queued_job) {
            (true, Some(_), Some(job_id)) => !self.claimed_job(job_id)?,
            (false, None, None) => w.first_pending || w.sha != sha,
            _ => false,
        };
        if !w.extras.is_empty() {
            self.require_allowed(false, w.worker)?;
            let approved = self.additional()?;
            ensure!(
                !w.either && w.extras.iter().all(|id| approved.contains(id)),
                "The scheduled workers changed."
            );
        }
        if w.either && !w.fleet {
            ensure!(
                !self.manager_only && w.worker.and_then(|id| self.computers.find(id)).is_some(),
                "The paired computer changed. Review your choice."
            );
        }
        ensure!(
            w.version == version && pending && w.allows(job.worker_id),
            "This change is no longer pending"
        );
        job.automatic = true;
        job.repo_id = Some(w.repo);
        if job.branch.is_none() {
            job.branch = Some(w.branch.clone());
        }
        job.sha = sha.clone();
        // Commit the first claim and the new baseline together, even if the
        // build later fails. A restart must never repeat an assigned job.
        w.first_pending = false;
        w.sha = sha;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO jobs(name,project,body) VALUES(?1,?2,?3)",
            rusqlite::params![job.name, self.storage_key(), serde_json::to_string(job)?],
        )?;
        tx.execute(
            "UPDATE watches SET body=?1 WHERE project=?2",
            rusqlite::params![serde_json::to_string(&w)?, self.storage_key()],
        )?;
        tx.commit()?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn either_watch(id: Uuid) -> Watch {
        Watch {
            extras: vec![],
            worker: Some(id),
            either: true,
            fleet: false,
            first_pending: false,
            queue: false,
            version: Uuid::new_v4(),
            repo: 1,
            branch: "main".into(),
            computer: "Pair".into(),
            sha: "previous".into(),
            warning: None,
            review_run: None,
        }
    }
    fn pair(m: &mut Manager, id: Uuid, online: bool, free: u64, busy: bool) {
        let worker = crate::link::Link::reported(id, online, free, busy);
        m.computers = crate::link::pairing::Computers::new(Default::default(), Some(worker), None);
        m.set_allowed(crate::placement::Allowed {
            local: true,
            worker: Some(id),
        })
        .unwrap();
    }

    #[tokio::test]
    async fn denied_project_does_not_tie_up_shared_capacity() {
        use axum::{Router, http::StatusCode, routing::get};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = crate::tests::fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let calls = Arc::new(AtomicUsize::new(0));
        let requests = calls.clone();
        let routes = Router::new()
            .route(
                "/",
                get(move || {
                    let n = requests.fetch_add(1, Ordering::SeqCst);
                    async move {
                        match n {
                            0 => (StatusCode::FORBIDDEN, "private response"),
                            1 => (StatusCode::TOO_MANY_REQUESTS, "private response"),
                            _ => (StatusCode::NOT_FOUND, "private response"),
                        }
                    }
                }),
            )
            .fallback(|| async { StatusCode::FORBIDDEN });
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 20, false);
        let mut w = either_watch(id);
        w.either = false;
        m.write_watch(&w).unwrap();
        for expected in ["denied access", "limiting requests", "couldn’t find"] {
            m.poll(w.clone(), &mut Scan::default()).await.unwrap();
            let warning = m.watch().unwrap().unwrap().warning.unwrap();
            assert!(warning.contains(expected) && !warning.contains("private response"));
            assert!(m.jobs().unwrap().is_empty());
            assert_eq!(m.last_scan(&w), None);
        }
        let (job, stop) = m.start(Scenario::Project, true).unwrap();
        let result = m.drive(job, stop).await.unwrap();
        assert_eq!(result.result.as_deref(), Some("error"));
        assert_eq!(result.cleanup, "clean");
        assert!(result.no_cleanup && result.detail.unwrap().contains("couldn’t find"));
        assert!(m.occupancy().unwrap().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        let mut other = m.clone();
        other.project = "example/other".into();
        assert!(other.start(Scenario::Project, true).is_err());
        other
            .set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(id),
            })
            .unwrap();
        assert!(other.start(Scenario::Project, true).is_ok());
        server.abort();
    }

    #[tokio::test]
    async fn incomplete_project_cannot_start_or_consume_a_request() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = crate::tests::fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let repaired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let branch = repaired.clone();
        let routes=Router::new()
            .route("/",get(|| async {Json(json!({"private":true,"archived":false,"fork":false,"id":1,"default_branch":"main"}))}))
            .route("/commits/HEAD",get(move || {
                let sha=if branch.load(Ordering::SeqCst) {"fixed"}else{"current"};
                async move {Json(json!({"sha":sha}))}
            }))
            .route("/git/trees/fixed",get(||async {Json(json!({"truncated":false,"tree":[
                {"path":"package.json","mode":"100644","type":"blob","size":55},
                {"path":"package-lock.json","mode":"100644","type":"blob","size":120}
            ]}))}))
            .route("/contents/package.json",get(|uri:axum::http::Uri|async move {
                assert_eq!(uri.query(),Some("ref=fixed"));
                r#"{"scripts":{"test":"run tests"}}"#
            }))
            .route("/contents/.github/workflows/gitterup-project.yml",get(|| async {include_str!("../.github/workflows/gitterup-project.yml")}))
            .route("/actions/workflows/gitterup-project.yml/runs",get(||async {Json(json!({"workflow_runs":[{
                "status":"queued","id":42,"display_title":"GitterUp project check","event":"workflow_dispatch",
                "path":".github/workflows/gitterup-project.yml","run_attempt":1,"head_branch":"main",
                "head_sha":"current","repository":{"id":1},"head_repository":{"id":1}}]}))}))
            .route("/actions/runs/42/jobs",get(||async {Json(json!({"total_count":1,"jobs":[{
                "id":43,"run_id":42,"run_attempt":1,"head_sha":"current","head_branch":"main","name":"verify",
                "status":"queued","runner_id":null,"labels":["self-hosted","Linux","gitterup-42"]}]}))}))
            .route("/git/trees/current",get(move || {
                counter.fetch_add(1,Ordering::SeqCst);
                async {Json(json!({"truncated":false,"tree":[]}))}
            }));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 20, false);
        let message = "No test instructions";
        assert!(
            m.enable(Target::Paired, crate::watch::Trigger::Changes)
                .await
                .unwrap_err()
                .to_string()
                .contains(message)
        );
        assert!(m.watch().unwrap().is_none());
        assert!(
            m.enqueue(Scenario::Project, false, Some(id), vec![])
                .await
                .err()
                .unwrap()
                .to_string()
                .contains(message)
        );
        assert!(m.waiting().unwrap().is_none());
        let mut w = either_watch(id);
        w.queue = false;
        w.either = false;
        m.write_watch(&w).unwrap();
        let mut scan = Scan::default();
        m.poll(w.clone(), &mut scan).await.unwrap();
        assert!(scan.ready.is_none());
        let saved = m.watch().unwrap().unwrap();
        assert_eq!(saved.sha, "previous");
        let warning = saved.warning.unwrap();
        assert!(warning.contains(message));
        assert!(!m.claimed_job(42).unwrap());
        assert!(m.jobs().unwrap().is_empty());
        let mut idle = either_watch(id);
        idle.either = false;
        idle.sha = "current".into();
        m.write_watch(&idle).unwrap();
        m.poll(idle, &mut Scan::default()).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        let (job, stop) = m.start(Scenario::Project, true).unwrap();
        let result = m.drive(job, stop).await.unwrap();
        assert!(result.no_cleanup && result.cleanup == "clean");
        assert!(result.run_id.is_none() && result.runner_id.is_none());
        assert!(result.detail.unwrap().contains(message));
        assert!(m.occupancy().unwrap().is_empty());
        let mut watch = either_watch(id);
        watch.either = false;
        m.write_watch(&watch).unwrap();
        let mut attempt = Scan::default();
        m.poll(watch.clone(), &mut attempt).await.unwrap();
        assert!(m.watch().unwrap().unwrap().warning.is_some());
        repaired.store(true, Ordering::SeqCst);
        let mut next = Scan::default();
        m.poll(watch, &mut next).await.unwrap();
        assert_eq!(next.ready.unwrap().sha, "fixed");
        assert!(m.watch().unwrap().unwrap().warning.is_none());
        let waiting = m
            .enqueue(Scenario::Project, false, Some(id), vec![])
            .await
            .unwrap();
        assert_eq!(json!(waiting)["sha"], "fixed");
        server.abort();
    }

    #[tokio::test]
    async fn dashboard_only_reports_successful_scans_for_the_current_watch() {
        use axum::{Json, Router, routing::get};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = crate::tests::fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let routes=Router::new()
            .route("/",get(|| async {Json(serde_json::json!({"private":true,"archived":false,"fork":false,"id":1,"default_branch":"main"}))}))
            .route("/commits/HEAD",get(|| async {Json(serde_json::json!({"sha":"previous"}))}))
            .route("/contents/.github/workflows/gitterup-project.yml",get(|| async {include_str!("../.github/workflows/gitterup-project.yml")}));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 20, false);
        let mut w = either_watch(id);
        w.either = false;
        m.write_watch(&w).unwrap();
        assert_eq!(m.last_scan(&w), None);
        let mut scan = Scan::default();
        pair(&mut m, id, false, 20, false);
        m.poll(w.clone(), &mut scan).await.unwrap();
        assert!(scan.requested.is_none());
        assert!(m.watch().unwrap().unwrap().warning.is_some());
        pair(&mut m, id, true, 20, false);
        m.poll(w.clone(), &mut scan).await.unwrap();
        assert!(scan.requested.is_some());
        assert!(m.watch().unwrap().unwrap().warning.is_none());
        let writes = m.db.lock().unwrap().total_changes();
        m.poll(w.clone(), &mut Scan::default()).await.unwrap();
        let time = m.last_scan(&w).unwrap();
        assert_eq!(m.db.lock().unwrap().total_changes(), writes);
        assert!(m.jobs().unwrap().is_empty());
        let mut other = m.clone();
        other.project = "example/other".into();
        assert_eq!(other.last_scan(&w), None);
        pair(&mut m, id, false, 20, false);
        m.poll(w.clone(), &mut Scan::default()).await.unwrap();
        assert!(m.watch().unwrap().unwrap().warning.is_some());
        assert_eq!(m.last_scan(&w), Some(time));
        let old = w.version;
        w.version = Uuid::new_v4();
        m.write_watch(&w).unwrap();
        m.report_scan(old, None).unwrap();
        assert_eq!(m.last_scan(&w), None);
        w.queue = true;
        m.write_watch(&w).unwrap();
        pair(&mut m, id, true, 20, false);
        m.poll(w.clone(), &mut Scan::default()).await.unwrap();
        assert!(
            m.watch()
                .unwrap()
                .unwrap()
                .warning
                .unwrap()
                .contains("queue")
        );
        assert_eq!(m.last_scan(&w), None);
        server.abort();
    }

    #[tokio::test]
    async fn skipped_queue_requests_never_claim_or_hide_eligible_work() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = crate::tests::fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let item = |id, sha: &str, head_repo: u64| {
            json!({
                "id":id, "head_sha":sha, "status":"queued",
                "event":"pull_request", "head_branch":"feature/test",
                "repository":{"id":1}, "head_repository":{"id":head_repo}
            })
        };
        let rows = Arc::new(std::sync::Mutex::new(vec![item(1, "fork-sha", 2)]));
        let response = rows.clone();
        let routes = Router::new()
            .route(
                "/",
                get(|| async {
                    Json(json!({"private":true,"archived":false,"fork":false,"id":1,"default_branch":"main"}))
                }),
            )
            .route(
                "/commits/HEAD",
                get(|| async { Json(json!({"sha":"tip"})) }),
            )
            .route(
                "/actions/runs",
                get(move || {
                    let runs = response.lock().unwrap().clone();
                    async move { Json(json!({"workflow_runs":runs})) }
                }),
            )
            .route(
                "/actions/runs/5/jobs",
                get(|| async {
                    Json(json!({"total_count":2,"jobs":[
                        {"id":6,"run_id":5,"head_sha":"pr-sha","head_branch":"feature/test","name":"lint",
                         "status":"queued","runner_id":null,"labels":["ubuntu-latest"]},
                        {"id":7,"run_id":5,"head_sha":"pr-sha","head_branch":"feature/test","name":"check",
                         "status":"queued","runner_id":null,"labels":["self-hosted","Linux","gitterup"]}
                    ]}))
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 20, false);
        let mut w = either_watch(id);
        w.queue = true;
        w.either = false;
        m.write_watch(&w).unwrap();
        let mut scan = Scan::default();
        m.poll(w.clone(), &mut scan).await.unwrap();
        assert!(scan.ready.is_none());
        assert!(m.watch().unwrap().unwrap().warning.is_none());
        rows.lock().unwrap().push(item(5, "pr-sha", 1));
        m.poll(w.clone(), &mut scan).await.unwrap();
        let candidate = scan.ready.take().unwrap();
        let ticket = candidate.ticket.unwrap();
        assert_eq!(ticket.run, 5);
        assert_eq!(ticket.job, 7);
        assert_eq!(ticket.label, "gitterup");
        assert_eq!(candidate.sha, "pr-sha");
        assert!(!m.claimed_job(7).unwrap());
        rows.lock().unwrap().clear();
        m.poll(w, &mut scan).await.unwrap();
        assert!(m.jobs().unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn offline_worker_can_join_only_an_approved_flexible_watch() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = crate::tests::fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let routes=Router::new()
            .route("/",get(||async {Json(json!({"private":true,"archived":false,"fork":false,"id":1,"default_branch":"main"}))}))
            .route("/commits/HEAD",get(||async {Json(json!({"sha":"tip"}))}))
            .route("/contents/.github/workflows/gitterup-project.yml",get(||async {include_str!("../.github/workflows/gitterup-project.yml")}))
            .route("/git/trees/tip",get(||async {Json(json!({"truncated":false,"tree":[
                {"path":"package.json","mode":"100644","type":"blob","size":55},
                {"path":"package-lock.json","mode":"100644","type":"blob","size":120}
            ]}))}))
            .route("/contents/package.json",get(||async {r#"{"scripts":{"test":"run tests"}}"#}));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        for trigger in [Trigger::Changes, Trigger::Queue, Trigger::FirstAndChanges] {
            let queue = trigger == Trigger::Queue;
            pair(&mut m, id, false, 20, false);
            assert!(m.enable(Target::Worker(id), trigger).await.is_err());
            assert!(
                m.enable(Target::Either(Uuid::new_v4()), trigger)
                    .await
                    .is_err()
            );
            m.enable(Target::Either(id), trigger).await.unwrap();
            let w = m.watch().unwrap().unwrap();
            assert_eq!((w.worker, w.queue, w.either), (Some(id), queue, true));
            assert_eq!(w.sha, "tip");
            assert_eq!(w.first_pending, trigger == Trigger::FirstAndChanges);
            assert!(!m.choose_available(&w, true).unwrap());
            assert!(m.choose_available(&w, false).is_err());
            pair(&mut m, id, true, 20, false);
            assert!(m.choose_available(&w, true).unwrap());
            m.set_allowed(crate::placement::Allowed {
                local: false,
                worker: Some(id),
            })
            .unwrap();
            assert!(m.watch().unwrap().is_none());
            assert!(m.enable(Target::Either(id), trigger).await.is_err());
            assert!(m.jobs().unwrap().is_empty());
            let second = m.computers.add_ready_worker();
            assert!(m.enable_workers(id, vec![second], trigger).await.is_err());
            m.change_manual(id, second, true).unwrap();
            assert!(m.enable_workers(id, vec![], trigger).await.is_err());
            m.enable_workers(id, vec![second], trigger).await.unwrap();
            let saved = m.watch().unwrap().unwrap();
            assert_eq!(saved.extras, vec![second]);
            assert_eq!(saved.first_pending, trigger == Trigger::FirstAndChanges);
            assert!(!saved.either && saved.queue == queue && !saved.allows(None));
            m.change_manual(id, second, false).unwrap();
            assert!(m.watch().unwrap().is_none());
        }
        // Pending survives a disconnect, but turning off cancels the old
        // poll even when the project and revision remain exactly the same.
        pair(&mut m, id, true, 20, false);
        m.enable(Target::Worker(id), Trigger::FirstAndChanges)
            .await
            .unwrap();
        let old = m.watch().unwrap().unwrap();
        m.disable().unwrap();
        m.enable(Target::Worker(id), Trigger::FirstAndChanges)
            .await
            .unwrap();
        pair(&mut m, id, false, 20, false);
        let mut scan = Scan::default();
        m.poll(m.watch().unwrap().unwrap(), &mut scan)
            .await
            .unwrap();
        assert!(scan.ready.is_none() && m.watch().unwrap().unwrap().first_pending);
        pair(&mut m, id, true, 20, false);
        let current = m.watch().unwrap().unwrap();
        m.poll(current.clone(), &mut scan).await.unwrap();
        let candidate = scan.ready.unwrap();
        assert_eq!(candidate.sha, "tip");
        let assign = |version| {
            m.reserve(
                Scenario::Project,
                Target::Worker(id),
                Some((version, candidate.sha.clone(), None)),
            )
        };
        assert!(assign(old.version).is_err());
        assert!(m.watch().unwrap().unwrap().first_pending);
        let (job, _) = assign(current.version).unwrap();
        assert!(job.automatic && job.run_id.is_none());
        let saved = m.watch().unwrap().unwrap();
        assert!(!saved.first_pending);
        let mut next = Scan::default();
        m.poll(saved, &mut next).await.unwrap();
        assert!(next.requested.is_some() && next.ready.is_none());
        assert_eq!(m.jobs().unwrap().len(), 1);
        server.abort();
    }

    #[test]
    fn automatic_pool_rechecks_capacity_access_and_schedule_under_the_lock() {
        let mut m = crate::tests::fixture();
        m.manager_only = true;
        let primary = m.computers.add_ready_worker();
        let second = m.computers.add_ready_worker();
        let later = m.computers.add_ready_worker();
        m.set_allowed(crate::placement::Allowed {
            local: false,
            worker: Some(primary),
        })
        .unwrap();
        m.change_manual(primary, second, true).unwrap();
        let mut w = either_watch(primary);
        w.either = false;
        w.extras = vec![second];
        m.write_watch(&w).unwrap();
        m.change_manual(primary, later, true).unwrap();
        let reserve = |v, sha: &str| {
            m.reserve(
                Scenario::Project,
                Target::Available(primary),
                Some((v, sha.into(), None)),
            )
        };
        assert!(reserve(Uuid::new_v4(), "next").is_err());
        assert_eq!(
            m.scheduled_worker(primary, w.version, &m.active.lock().unwrap())
                .unwrap(),
            Some(primary)
        );
        m.set_paused(&primary.to_string(), true).unwrap();
        let (job, _) = reserve(w.version, "next").unwrap();
        assert!(job.automatic);
        assert_eq!(job.worker_id, Some(second));
        assert!(reserve(w.version, "later").is_err());
        assert_eq!(m.watch().unwrap().unwrap().sha, "next");
        m.set_paused(&primary.to_string(), false).unwrap();
        assert!(reserve(w.version, "next").is_err());
        m.change_manual(primary, later, false).unwrap();
        assert!(m.watch().unwrap().is_some());
        m.disable().unwrap();
        assert!(reserve(w.version, "later").is_err());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn fixed_worker_low_on_space_keeps_the_revision_unclaimed() {
        let mut m = crate::tests::fixture();
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 14, false);
        let mut w = either_watch(id);
        w.either = false;
        for queue in [false, true] {
            w.queue = queue;
            m.write_watch(&w).unwrap();
            m.poll(w.clone(), &mut Scan::default()).await.unwrap();
            let saved = m.watch().unwrap().unwrap();
            assert!(saved.warning.unwrap().contains("15 GiB"));
            assert_eq!(saved.sha, "previous");
            assert!(m.jobs().unwrap().is_empty());
        }
    }

    #[test]
    fn manual_choice_never_creates_a_schedule_or_follows_a_replacement() {
        let mut m = crate::tests::fixture();
        let id = Uuid::new_v4();
        pair(&mut m, id, true, 20, false);
        let request = |manager: &Manager, approved| {
            manager.reserve(Scenario::Project, Target::Either(approved), None)
        };
        assert!(request(&m, Uuid::new_v4()).is_err());
        m.manager_only = true;
        assert!(request(&m, id).is_err());
        m.manager_only = false;
        m.set_checks(false).unwrap();
        assert!(request(&m, id).is_err());
        m.set_checks(true).unwrap();
        m.set_paused("local", true).unwrap();
        let (job, _) = request(&m, id).unwrap();
        assert_eq!(job.worker_id, Some(id));
        assert!(!job.automatic);
        assert!(request(&m, id).is_err());
        assert!(m.watch().unwrap().is_none());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }

    #[test]
    fn either_prefers_the_pair_and_skips_busy_paused_and_unavailable_hosts() {
        let mut m = crate::tests::fixture();
        let id = Uuid::new_v4();
        let w = either_watch(id);
        for (online, free, busy) in [(false, 30, false), (true, 14, false), (true, 20, true)] {
            pair(&mut m, id, online, free, busy);
            assert!(!m.choose_available(&w, true).unwrap());
            assert!(m.choose_available(&w, false).is_err());
        }
        pair(&mut m, id, true, 15, false);
        assert!(m.choose_available(&w, true).unwrap());
        m.set_paused(&id.to_string(), true).unwrap();
        assert!(!m.choose_available(&w, true).unwrap());
        m.set_paused("local", true).unwrap();
        assert!(m.choose_available(&w, true).is_err());
        m.set_paused(&id.to_string(), false).unwrap();
        assert!(m.choose_available(&w, false).unwrap());
        m.set_paused("local", false).unwrap();
        let (job, _) = m.start(Scenario::Check, true).unwrap();
        assert!(!m.choose_available(&w, true).unwrap());
        m.release(&job);
        // A crash can release the in-memory reservation before cleanup.
        assert!(!m.choose_available(&w, true).unwrap());
        m.manager_only = true;
        assert!(m.choose_available(&w, true).is_err());
    }
    #[test]
    fn unavailable_worker_rejects_manual_runs_without_creating_history() {
        let mut m = crate::tests::fixture();
        let id = Uuid::new_v4();
        for (disk, busy, message) in [(14, false, "15 GiB"), (24, true, "busy")] {
            pair(&mut m, id, true, disk, busy);
            for scenario in [Scenario::Check, Scenario::Project] {
                let failure = m.reserve(scenario, Target::Worker(id), None).err().unwrap();
                assert!(failure.to_string().contains(message));
            }
            assert!(m.jobs().unwrap().is_empty());
            assert!(m.active.lock().unwrap().is_empty());
        }
        m.set_paused(&id.to_string(), true).unwrap();
        let error = m.start(Scenario::Check, true).err().unwrap();
        assert!(error.to_string().contains("Resume this computer"));
        m.set_paused(&id.to_string(), false).unwrap();
        pair(&mut m, id, true, 15, false);
        assert!(m.start(Scenario::Check, true).is_ok());
    }

    #[test]
    fn either_pins_identity_and_claims_a_revision_only_once() {
        let mut m = crate::tests::fixture();
        let id = Uuid::new_v4();
        let w = either_watch(id);
        let mut legacy = serde_json::to_value(&w).unwrap();
        legacy.as_object_mut().unwrap().remove("either");
        let pinned: Watch = serde_json::from_value(legacy).unwrap();
        assert!(!pinned.allows(None));
        assert!(pinned.allows(Some(id)));
        m.write_watch(&w).unwrap();
        pair(&mut m, id, true, 20, false);
        let reserve = |m: &Manager, remote, sha: &str| {
            m.reserve(
                Scenario::Project,
                Target::fixed(remote),
                Some((w.version, sha.into(), None)),
            )
        };
        let (job, _) = reserve(&m, false, "a").unwrap();
        assert_eq!(job.worker_id, None);
        assert!(reserve(&m, true, "a").is_err());
        let (job, _) = reserve(&m, true, "b").unwrap();
        assert_eq!(job.worker_id, Some(id));
        let mut restored = crate::tests::fixture();
        restored.db = m.db.clone();
        restored.computers = crate::link::pairing::Computers::new(
            Default::default(),
            Some(crate::link::Link::reported(Uuid::new_v4(), true, 30, false)),
            None,
        );
        assert!(restored.choose_available(&w, true).is_err());
        // Even if an earlier poll chose the local machine, replacement
        // invalidates both choices before the transaction can claim new work.
        let mut late = Job::new(&m.project, Scenario::Project);
        assert!(
            restored
                .claim(w.version, "later".into(), &mut late)
                .is_err()
        );
        assert!(!w.allows(Some(Uuid::new_v4())));
        assert_eq!(restored.watch().unwrap().unwrap().sha, "b");
        assert_eq!(restored.jobs().unwrap().len(), 2);
    }

    #[test]
    fn automatic_turns_rotate_by_owner_then_project() {
        let mut turns = Turns::default();
        let projects = ["alpha/one", "alpha/two", "alpha/three", "beta/one"];
        let mut order = Vec::new();
        for _ in 0..6 {
            let next = projects
                .iter()
                .min_by_key(|name| turns.priority(name))
                .unwrap();
            turns.record(next);
            order.push(*next);
        }
        assert_eq!(
            order,
            [
                "alpha/one",
                "beta/one",
                "alpha/two",
                "beta/one",
                "alpha/three",
                "beta/one"
            ]
        );
    }

    #[tokio::test]
    async fn disabled_project_drains_without_affecting_others_or_restarting_its_watch() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut m = crate::tests::fixture();
        m.db = crate::database(&path).unwrap();
        let mut other = m.clone();
        other.project = "example/other".into();
        let version = Uuid::new_v4();
        let watch = Watch {
            extras: vec![],
            either: false,
            fleet: false,
            version,
            first_pending: false,
            queue: true,
            repo: 1,
            branch: "main".into(),
            worker: None,
            computer: "Local".into(),
            sha: "original".into(),
            warning: None,
            review_run: None,
        };
        m.write_watch(&watch).unwrap();
        other.write_watch(&watch).unwrap();
        let (mut job, stop) = m.start(Scenario::Project, false).unwrap();
        m.set_checks(false).unwrap();
        assert!(!*stop.borrow());
        assert!(m.watch().unwrap().is_none());
        m.cancel(&job.name).unwrap();
        assert!(*stop.borrow());
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        m.release(&job);
        assert!(m.start(Scenario::Check, false).is_err());
        assert!(
            m.reserve(
                Scenario::Project,
                Target::Paired,
                Some((version, "sha".into(), None))
            )
            .is_err()
        );
        assert_eq!(
            m.enable(Target::Local, crate::watch::Trigger::Changes)
                .await
                .unwrap_err()
                .to_string(),
            "Checks are off for this project"
        );
        assert!(other.watch().unwrap().is_some());
        assert!(other.start(Scenario::Project, false).is_ok());
        drop(other);
        drop(m);
        let mut m = crate::tests::fixture();
        m.db = crate::database(&path).unwrap();
        assert!(m.checks_disabled().unwrap());
        assert!(m.watch().unwrap().is_none());
        m.set_checks(true).unwrap();
        assert!(!m.checks_disabled().unwrap());
        assert!(m.watch().unwrap().is_none());
        assert_eq!(m.jobs().unwrap()[0].name, job.name);
        drop(m);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn first_check_survives_restart_and_is_claimed_only_once() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let reopen = || {
            let mut m = crate::tests::fixture();
            m.db = crate::database(&path).unwrap();
            m
        };
        let mut w = either_watch(Uuid::new_v4());
        w.either = false;
        w.worker = None;
        let mut legacy = serde_json::to_value(&w).unwrap();
        legacy.as_object_mut().unwrap().remove("first_pending");
        let old: Watch = serde_json::from_value(legacy).unwrap();
        assert!(!old.first_pending);
        w.first_pending = true;
        reopen().write_watch(&w).unwrap();
        let claim = |m: &Manager, sha: &str| {
            m.reserve(
                Scenario::Project,
                Target::Local,
                Some((w.version, sha.into(), None)),
            )
        };
        let m = reopen();
        assert!(m.watch().unwrap().unwrap().first_pending);
        let (mut job, _) = claim(&m, &w.sha).unwrap();
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        drop(m);
        let m = reopen();
        assert!(!m.watch().unwrap().unwrap().first_pending);
        assert!(claim(&m, &w.sha).is_err());
        assert!(claim(&m, "new").is_ok());
        drop(m);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn queue_claim_survives_restart_and_rejects_an_old_setting() {
        use crate::github::queue::Ticket;
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut m = crate::tests::fixture();
        m.db = crate::database(&path).unwrap();
        let version = Uuid::new_v4();
        let mut w = Watch {
            extras: vec![],
            either: false,
            fleet: false,
            version,
            first_pending: false,
            queue: true,
            repo: 5,
            branch: "main".into(),
            worker: None,
            computer: "Local".into(),
            sha: "same".into(),
            warning: None,
            review_run: None,
        };
        m.write_watch(&w).unwrap();
        let take = |m: &Manager, run| {
            m.reserve(
                Scenario::Project,
                Target::Local,
                Some((
                    version,
                    "same".into(),
                    Some(Ticket {
                        run,
                        job: run + 1,
                        label: "gitterup".into(),
                        os: crate::link::GuestOs::Linux,
                        arch: None,
                        branch: "main".into(),
                        sha: "same".into(),
                        workflow_name: "CI".into(),
                        job_name: "Check".into(),
                    }),
                )),
            )
        };
        let (mut job, _) = take(&m, 10).unwrap();
        assert_eq!(job.run_id, Some(10));
        assert_eq!(job.queued_job, Some(11));
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        drop(m);
        let mut m = crate::tests::fixture();
        m.db = crate::database(&path).unwrap();
        assert!(take(&m, 10).is_err());
        assert!(
            m.reserve(
                Scenario::Project,
                Target::Local,
                Some((version, "other".into(), None))
            )
            .is_err()
        );
        w.version = Uuid::new_v4();
        m.write_watch(&w).unwrap();
        assert!(take(&m, 20).is_err());
        w.version = version;
        m.write_watch(&w).unwrap();
        assert!(take(&m, 20).is_ok());
        drop(m);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn opt_in_claim_and_disable_are_scoped() {
        let mut m = crate::tests::fixture();
        assert!(m.watch().unwrap().is_none());
        let version = Uuid::new_v4();
        let w = Watch {
            extras: vec![],
            either: false,
            fleet: false,
            first_pending: false,
            queue: false,
            version,
            repo: 1,
            branch: "main".into(),
            worker: None,
            computer: "Example".into(),
            sha: "one".into(),
            warning: None,
            review_run: None,
        };
        m.write_watch(&w).unwrap();
        let reserve = |m: &Manager, sha: &str| {
            m.reserve(
                Scenario::Project,
                Target::Local,
                Some((version, sha.into(), None)),
            )
        };
        assert!(reserve(&m, "one").is_err());
        let (mut job, _) = reserve(&m, "two").unwrap();
        assert!(job.automatic);
        assert_eq!(job.sha, "two");
        assert_eq!(m.watch().unwrap().unwrap().sha, "two");
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        m.release(&job);
        assert!(reserve(&m, "two").is_err());
        let original = m.project.clone();
        m.project = "example/other".into();
        assert!(m.watch().unwrap().is_none());
        m.project = original;
        m.disable().unwrap();
        assert!(reserve(&m, "three").is_err());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }

    #[test]
    fn mixed_fleet_isolates_linux_and_windows_x64_jobs() {
        use crate::{
            github::queue::Ticket,
            link::{Architecture, GuestOs, Link, pairing::Computers},
        };
        let mut m = crate::tests::fixture();
        m.manager_only = true;
        let linux_id = Uuid::new_v4();
        let windows_id = Uuid::new_v4();
        m.computers = Computers::new(Default::default(), None, None);
        m.computers.add_worker(Link::reported_platform(
            linux_id,
            true,
            GuestOs::Linux,
            Architecture::Arm64,
            40,
            false,
        ));
        m.computers.add_worker(Link::reported_platform(
            windows_id,
            true,
            GuestOs::Windows,
            Architecture::X64,
            80,
            false,
        ));
        let version = Uuid::new_v4();
        let w = Watch {
            extras: vec![],
            either: false,
            fleet: true,
            first_pending: false,
            queue: true,
            version,
            repo: 9,
            branch: "main".into(),
            worker: Some(linux_id),
            computer: "Shared fleet pool".into(),
            sha: String::new(),
            warning: None,
            review_run: None,
        };
        m.write_watch(&w).unwrap();

        let win_ticket = Ticket {
            run: 100,
            job: 101,
            label: "gitterup".into(),
            os: GuestOs::Windows,
            arch: Some(Architecture::X64),
            branch: "main".into(),
            sha: "abc".into(),
            workflow_name: "CI".into(),
            job_name: "Windows Build".into(),
        };
        let (win_job, _) = m
            .reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "abc".into(), Some(win_ticket.clone()))),
            )
            .unwrap();
        assert_eq!(win_job.worker_id, Some(windows_id));
        assert_eq!(win_job.os, GuestOs::Windows);
        assert_eq!(win_job.arch, Architecture::X64);

        // With the Windows worker busy, another Windows job cannot fall back to the Linux worker.
        let win_ticket_2 = Ticket {
            job: 102,
            ..win_ticket
        };
        assert!(
            m.reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "abc".into(), Some(win_ticket_2))),
            )
            .is_err()
        );

        // Meanwhile, a Linux job still routes cleanly to the Linux worker and never to Windows.
        let linux_ticket = Ticket {
            run: 200,
            job: 201,
            label: "gitterup".into(),
            os: GuestOs::Linux,
            arch: None,
            branch: "main".into(),
            sha: "def".into(),
            workflow_name: "CI".into(),
            job_name: "Linux Check".into(),
        };
        let (linux_job, _) = m
            .reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "def".into(), Some(linux_ticket.clone()))),
            )
            .unwrap();
        assert_eq!(linux_job.worker_id, Some(linux_id));
        assert_eq!(linux_job.os, GuestOs::Linux);
        assert_eq!(linux_job.arch, Architecture::Arm64);

        // Free the Windows worker while Linux stays busy: a second Linux job must NOT land on Windows.
        let mut finished_win = win_job;
        finished_win.cleanup = "clean".into();
        m.save(&finished_win).unwrap();
        m.release(&finished_win);
        let linux_ticket_2 = Ticket {
            job: 202,
            ..linux_ticket
        };
        assert!(
            m.reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "def".into(), Some(linux_ticket_2))),
            )
            .is_err()
        );
    }

    #[test]
    fn mixed_fleet_routes_macos_only_to_macos_capable_workers() {
        use crate::{
            github::queue::Ticket,
            link::{Architecture, GuestOs, Link, pairing::Computers},
        };
        let mut m = crate::tests::fixture();
        m.manager_only = true;
        let linux_only_id = Uuid::new_v4();
        let dual_mac_id = Uuid::new_v4();
        let windows_id = Uuid::new_v4();
        m.computers = Computers::new(Default::default(), None, None);
        m.computers.add_worker(Link::reported_platform(
            linux_only_id,
            true,
            GuestOs::Linux,
            Architecture::Arm64,
            22,
            false,
        ));
        m.computers.add_worker(Link::reported_platforms(
            dual_mac_id,
            true,
            vec![GuestOs::Linux, GuestOs::Macos],
            Architecture::Arm64,
            180,
            false,
        ));
        m.computers.add_worker(Link::reported_platform(
            windows_id,
            true,
            GuestOs::Windows,
            Architecture::X64,
            400,
            false,
        ));
        let version = Uuid::new_v4();
        let w = Watch {
            extras: vec![],
            either: false,
            fleet: true,
            first_pending: false,
            queue: true,
            version,
            repo: 10,
            branch: "main".into(),
            worker: Some(linux_only_id),
            computer: "Shared fleet pool".into(),
            sha: String::new(),
            warning: None,
            review_run: None,
        };
        m.write_watch(&w).unwrap();

        let mac_ticket = Ticket {
            run: 300,
            job: 301,
            label: "gitterup".into(),
            os: GuestOs::Macos,
            arch: Some(Architecture::Arm64),
            branch: "main".into(),
            sha: "mac123".into(),
            workflow_name: "macOS Check".into(),
            job_name: "macos".into(),
        };
        let (mac_job, _) = m
            .reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "mac123".into(), Some(mac_ticket.clone()))),
            )
            .unwrap();
        assert_eq!(mac_job.worker_id, Some(dual_mac_id));
        assert_eq!(mac_job.os, GuestOs::Macos);
        assert_eq!(mac_job.arch, Architecture::Arm64);

        // With the dual-OS Mac busy, another macOS job must NOT fall back to the Linux-only Mac or Windows PC.
        let mac_ticket_2 = Ticket {
            job: 302,
            ..mac_ticket
        };
        assert!(
            m.reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "mac123".into(), Some(mac_ticket_2))),
            )
            .is_err()
        );

        // A Linux job still routes cleanly to the free Linux-only Mac while the dual-OS Mac is running macOS.
        let linux_ticket = Ticket {
            run: 303,
            job: 304,
            label: "gitterup".into(),
            os: GuestOs::Linux,
            arch: None,
            branch: "main".into(),
            sha: "lin123".into(),
            workflow_name: "UI Check".into(),
            job_name: "ui".into(),
        };
        let (linux_job, _) = m
            .reserve(
                Scenario::Project,
                Target::Fleet,
                Some((version, "lin123".into(), Some(linux_ticket))),
            )
            .unwrap();
        assert_eq!(linux_job.worker_id, Some(linux_only_id));
        assert_eq!(linux_job.os, GuestOs::Linux);
    }
}
