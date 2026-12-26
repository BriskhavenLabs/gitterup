//! Read-only probes run concurrently. Only this loop can promote their results
//! into scheduled jobs, in the same rotation as saved manual requests.
use super::{Manager, Turns, Watch, owner};
use crate::{Scenario, Target, github::queue::Ticket};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tokio::task::{Id, JoinSet};
use uuid::Uuid;

const PARALLEL: usize = 3;
const INTERVAL: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(5);

pub(super) struct Candidate {
    pub(super) remote: bool,
    pub(super) sha: String,
    pub(super) ticket: Option<Ticket>,
}

#[derive(Default)]
pub(super) struct Scan {
    pub(super) requested: Option<Instant>,
    pub(super) ready: Option<Candidate>,
}

struct Completed {
    version: Uuid,
    scan: Scan,
    finished: Instant,
}

#[derive(Default)]
struct Probes {
    tasks: JoinSet<Completed>,
    running: HashMap<Id, (String, String)>,
    due: Vec<(Manager, Watch)>,
    completed: HashMap<String, Completed>,
}

impl Probes {
    fn collect(&mut self, result: Result<(Id, Completed), tokio::task::JoinError>) {
        match result {
            Ok((id, completed)) => {
                if let Some((key, _)) = self.running.remove(&id) {
                    self.completed.insert(key, completed);
                }
            }
            Err(error) => {
                self.running.remove(&error.id());
                eprintln!("Project lookup stopped: {error}");
            }
        }
    }

    // Wait briefly after a response so similarly timed checks are considered
    // together. A stalled connection cannot hold up completed lookups.
    async fn wait(&mut self) {
        if self.tasks.is_empty() {
            tokio::time::sleep(RETRY).await;
        } else if let Ok(Some(result)) =
            tokio::time::timeout(RETRY, self.tasks.join_next_with_id()).await
        {
            self.collect(result);
            if !self.tasks.is_empty() {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
    }

    fn consider(&mut self, manager: &Manager, w: Watch) -> Result<bool> {
        let key = manager.storage_key();
        if self.running.values().any(|(k, _)| k == &key) {
            return Ok(false);
        }
        if let Some(previous) = self.completed.get_mut(&key)
            && previous.version == w.version
        {
            match previous.scan.requested {
                None if previous.finished.elapsed() < RETRY => return Ok(false),
                Some(start) if start.elapsed() < INTERVAL => {
                    if let Some(candidate) = previous.scan.ready.take() {
                        let target = if w.fleet {
                            Target::Fleet
                        } else if w.extras.is_empty() {
                            Target::fixed(candidate.remote)
                        } else {
                            Target::Available(w.worker.context("Choose a primary worker.")?)
                        };
                        let revision = (w.version, candidate.sha, candidate.ticket);
                        let reservation =
                            manager.reserve(Scenario::Project, target, Some(revision));
                        // A competing manual request may have taken the slot.
                        // Check the current revision again before another attempt.
                        if reservation.is_err() {
                            previous.scan.requested = None;
                            previous.finished = Instant::now();
                        }
                        let (job, rx) = reservation?;
                        if w.queue {
                            self.completed.remove(&key);
                        }
                        let manager = manager.clone();
                        tokio::spawn(async move {
                            if let Err(error) = manager.drive(job, rx).await {
                                eprintln!("Automatic check could not finish: {error}");
                            }
                        });
                        return Ok(true);
                    }
                    return Ok(false);
                }
                _ => (),
            }
        }
        if self.tasks.len() < PARALLEL {
            self.due.push((manager.clone(), w));
        }
        Ok(false)
    }

    // Give different owners a chance to use the available lookup slots.
    // Keep reservation order independent so a large catalog never costs
    // an organization its next turn when several projects are ready.
    fn launch(&mut self) {
        let mut counts = HashMap::<String, usize>::new();
        for (_, org) in self.running.values() {
            *counts.entry(org.clone()).or_default() += 1;
        }
        let mut due = std::mem::take(&mut self.due)
            .into_iter()
            .map(|(manager, w)| {
                let org = owner(&manager.project);
                let count = counts.entry(org.clone()).or_default();
                *count += 1;
                (*count, org, manager, w)
            })
            .collect::<Vec<_>>();
        due.sort_by_key(|(depth, ..)| *depth);
        for (_, org, manager, w) in due.into_iter().take(PARALLEL - self.tasks.len()) {
            let key = manager.storage_key();
            let id = self
                .tasks
                .spawn(async move {
                    let mut scan = Scan::default();
                    let version = w.version;
                    if let Err(error) = manager.poll(w, &mut scan).await {
                        eprintln!("Automatic check paused: {error}");
                    }
                    Completed {
                        version,
                        scan,
                        finished: Instant::now(),
                    }
                })
                .id();
            self.running.insert(id, (key, org));
        }
    }

    fn schedule(&mut self, manager: &Manager) -> Result<bool> {
        if manager.run_waiting()? {
            return Ok(true);
        }
        let Some(w) = manager.watch()? else {
            return Ok(false);
        };
        if !w.fleet
            && !w.either
            && w.extras.is_empty()
            && (manager.active.lock().unwrap().contains_key(&w.worker)
                || manager
                    .occupancy()?
                    .contains_key(&crate::computer_key(w.worker)))
        {
            return Ok(false);
        }
        self.consider(manager, w)
    }
}

/// Schedule waiting and automatic checks for the shared catalog until shutdown.
/// Log failures per project and keep serving other projects. Never hold the
/// catalog or database lock across a network wait. No return value.
pub(crate) async fn monitor(catalog: Arc<RwLock<Vec<Manager>>>) {
    let mut turns = Turns::restore(&catalog.read().unwrap()).unwrap_or_else(|error| {
        eprintln!("Could not restore project rotation: {error}");
        Turns::default()
    });
    let mut probes = Probes::default();
    loop {
        while let Some(result) = probes.tasks.try_join_next_with_id() {
            probes.collect(result);
        }
        let mut projects = catalog.read().unwrap().clone();
        for manager in &projects {
            if let Err(error) = manager.resume_cleanup() {
                eprintln!("Could not resume worker cleanup: {error}");
            }
        }
        projects.sort_by_cached_key(|m| turns.priority(&m.project));
        let mut ran = false;
        for manager in &projects {
            match probes.schedule(manager) {
                Ok(true) => {
                    turns.record(&manager.project);
                    ran = true;
                    break;
                }
                Ok(false) => (),
                Err(error) => eprintln!("Could not schedule check: {error}"),
            }
        }
        if ran {
            // Capacity and order just changed. Rebuild the list before probing.
            probes.due.clear();
        } else {
            probes.launch();
            probes.wait().await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Job,
        link::{Link, pairing::Computers},
        tests::fixture,
    };
    use axum::{Json, Router, routing::get};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::{net::TcpListener, time::timeout};

    #[test]
    fn rotation_survives_a_restart_between_every_turn() {
        let file = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let names = ["alpha/one", "alpha/two", "alpha/three", "beta/one"];
        let mut order = Vec::new();
        for round in 0..6 {
            let mut base = fixture();
            base.db = crate::database(&file).unwrap();
            let projects = names.map(|name| Manager {
                project: name.into(),
                ..base.clone()
            });
            let turns = Turns::restore(&projects).unwrap();
            let next = projects
                .iter()
                .min_by_key(|m| turns.priority(&m.project))
                .unwrap();
            order.push(next.project.clone());
            let mut job = Job::new(&next.project, Scenario::Project);
            if round % 2 == 0 {
                job.automatic = true;
            } else {
                job.waiting_id = Some(Uuid::new_v4());
            }
            next.save(&job).unwrap();
            // A later direct button press must not cost another project its turn.
            let other = &projects[if round % 2 == 0 { 3 } else { 0 }];
            other
                .save(&Job::new(&other.project, Scenario::Check))
                .unwrap();
            job.result = Some("success".into());
            next.save(&job).unwrap();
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
        std::fs::remove_file(file).unwrap();
    }

    #[tokio::test]
    async fn late_lookup_cannot_restart_a_disabled_watch_or_claim_its_replacement() {
        let mut m = fixture();
        let id = Uuid::new_v4();
        m.computers = Computers::new(
            Default::default(),
            Some(Link::reported(id, true, 30, false)),
            None,
        );
        let original = Watch {
            extras: vec![],
            worker: Some(id),
            first_pending: false,
            queue: false,
            either: false,
            fleet: false,
            version: Uuid::new_v4(),
            repo: 1,
            branch: "main".into(),
            computer: "worker".into(),
            sha: "before".into(),
            warning: None,
            review_run: None,
        };
        m.set_allowed(crate::placement::Allowed {
            local: true,
            worker: Some(id),
        })
        .unwrap();
        m.write_watch(&original).unwrap();
        let mut probes = Probes::default();
        let version = original.version;
        let task = probes.tasks.spawn(async move {
            Completed {
                version,
                finished: Instant::now(),
                scan: Scan {
                    requested: Some(Instant::now()),
                    ready: Some(Candidate {
                        remote: true,
                        sha: "late".into(),
                        ticket: None,
                    }),
                },
            }
        });
        probes
            .running
            .insert(task.id(), (m.storage_key(), owner(&m.project)));
        m.disable().unwrap();
        probes.wait().await;
        assert!(!probes.schedule(&m).unwrap());
        assert!(m.watch().unwrap().is_none());
        let replacement = Watch {
            version: Uuid::new_v4(),
            sha: "replacement".into(),
            ..original.clone()
        };
        m.write_watch(&replacement).unwrap();
        assert!(!probes.schedule(&m).unwrap());
        assert_eq!(probes.due.len(), 1);
        // Even when the settings change between reading and reserving,
        // the database transaction rejects the old version.
        assert!(probes.consider(&m, original).is_err());
        assert_eq!(m.watch().unwrap().unwrap().sha, "replacement");
        assert!(m.jobs().unwrap().is_empty() && m.occupancy().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_stalled_owner_cannot_block_another_owners_scan() {
        let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fast = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fast_port = fast.local_addr().unwrap().port();
        let calls = Arc::new(AtomicUsize::new(0));
        let requests = calls.clone();
        let routes=Router::new()
            .route("/",get(move ||{
                requests.fetch_add(1,Ordering::SeqCst);
                async { Json(serde_json::json!({"private":true,"archived":false,"fork":false,"id":1,"default_branch":"main"})) }
            }))
            .route("/commits/HEAD",get(||async { Json(serde_json::json!({"sha":"current"})) }))
            .route("/contents/.github/workflows/gitterup-project.yml",get(||async {include_str!("../../.github/workflows/gitterup-project.yml")}));
        let server = tokio::spawn(async move { axum::serve(fast, routes).await.unwrap() });
        let mut base = fixture();
        let id = Uuid::new_v4();
        base.computers = Computers::new(
            Default::default(),
            Some(Link::reported(id, true, 25, false)),
            None,
        );
        let mut projects = Vec::new();
        for name in ["alpha/one", "alpha/two", "alpha/three", "beta/one"] {
            let mut m = Manager {
                project: name.into(),
                ..base.clone()
            };
            m.gh.use_test_server(if name.starts_with("beta/") {
                fast_port
            } else {
                slow.local_addr().unwrap().port()
            });
            let w = Watch {
                extras: vec![],
                worker: Some(id),
                first_pending: false,
                queue: false,
                either: false,
                fleet: false,
                version: Uuid::new_v4(),
                repo: 1,
                branch: "main".into(),
                computer: "worker".into(),
                sha: "current".into(),
                warning: None,
                review_run: None,
            };
            m.set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(id),
            })
            .unwrap();
            m.write_watch(&w).unwrap();
            projects.push(m);
        }
        let beta = projects[3].clone();
        let watch = beta.watch().unwrap().unwrap();
        let scheduler = tokio::spawn(monitor(Arc::new(RwLock::new(projects))));
        timeout(Duration::from_secs(4), async {
            // Two requests stay open. The third slot belongs to the second owner.
            let _first = slow.accept().await.unwrap();
            let _second = slow.accept().await.unwrap();
            while beta.last_scan(&watch).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
            // The remaining slow project gets the slot vacated by the fast one.
            let _third = slow.accept().await.unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert!(beta.occupancy().unwrap().is_empty());
        })
        .await
        .unwrap();
        scheduler.abort();
        server.abort();
    }
}
