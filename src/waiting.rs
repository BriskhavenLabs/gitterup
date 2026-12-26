//! Store one manual request per project without allocating a guest or a runner.
//! The move from waiting to running is a single database transaction.
use crate::{Job, Manager, Scenario, Target, computer_key, link::Capacity, now};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Waiting {
    id: Uuid,
    scenario: Scenario,
    worker: Option<Uuid>,
    // Keep legacy request bytes stable for the atomic compare-and-delete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extras: Vec<Uuid>,
    local: bool,
    branch: String,
    sha: String,
    repo: u64,
    requested: u64,
}

impl Manager {
    /// Return this project's pending request, if present. Propagate database or decoding errors.
    pub(crate) fn waiting(&self) -> Result<Option<Waiting>> {
        let body: Option<String> = self
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT body FROM waiting WHERE project=?1",
                [self.storage_key()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(body.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    /// Verify the requested check and save the exact revision for the approved computers.
    /// Reject a duplicate, changed pairing, disabled project or failed GitHub inspection.
    pub(crate) async fn enqueue(
        &self,
        scenario: Scenario,
        local: bool,
        worker: Option<Uuid>,
        extras: Vec<Uuid>,
    ) -> Result<Waiting> {
        self.require_checks()?;
        self.require_queue_targets(local, worker, &extras)?;
        ensure!(
            self.waiting()?.is_none(),
            "A check is already waiting for this project."
        );
        let (branch, sha, repo) = self.gh.inspect(scenario).await?;
        if scenario == Scenario::Project {
            self.gh.require_tests(&sha).await?;
        }
        let item = Waiting {
            id: Uuid::new_v4(),
            scenario,
            local,
            worker,
            extras,
            branch,
            sha,
            repo,
            requested: now(),
        };
        self.store_waiting(&item)?;
        Ok(item)
    }

    // Compare the complete displayed set before inspection and again under
    // the reservation lock. An existing request never inherits later grants.
    fn require_queue_targets(
        &self,
        local: bool,
        worker: Option<Uuid>,
        extras: &[Uuid],
    ) -> Result<()> {
        self.require_allowed(local, worker)?;
        if !extras.is_empty() {
            ensure!(
                !local && worker.is_some() && extras == self.additional()?,
                "The allowed workers changed. Review the computers before queuing."
            );
        }
        Ok(())
    }

    fn store_waiting(&self, item: &Waiting) -> Result<()> {
        let _lock = self.active.lock().unwrap();
        self.require_checks()?;
        self.require_queue_targets(item.local, item.worker, &item.extras)?;
        ensure!(
            !item.local || !self.manager_only,
            "Choose the paired computer."
        );
        if let Some(id) = item.worker {
            self.paired(id)?;
        } else {
            ensure!(item.local, "Choose a computer.");
        }
        let rows = self.db.lock().unwrap().execute(
            "INSERT INTO waiting(project,body) VALUES(?1,?2) ON CONFLICT(project) DO NOTHING",
            params![self.storage_key(), serde_json::to_string(item)?],
        )?;
        ensure!(rows == 1, "A check is already waiting for this project.");
        Ok(())
    }

    /// Remove the named request only while it is waiting. Fail if it started or changed.
    pub(crate) fn unqueue(&self, id: Uuid) -> Result<()> {
        let _lock = self.active.lock().unwrap();
        let rows = self.db.lock().unwrap().execute(
            "DELETE FROM waiting WHERE project=?1 AND json_extract(body,'$.id')=?2",
            params![self.storage_key(), id.to_string()],
        )?;
        ensure!(
            rows == 1,
            "This request is no longer waiting. Check recent checks."
        );
        Ok(())
    }

    // Selection is a hint. Reservation rechecks the chosen worker and promotion
    // rechecks the original request under the lock before either write commits.
    fn waiting_target(&self, item: &Waiting) -> Result<Option<Target>> {
        let free = |id: Option<Uuid>| -> Result<bool> {
            Ok(!self.is_paused(id)?
                && !self.occupancy()?.contains_key(&computer_key(id))
                && !self.active.lock().unwrap().contains_key(&id))
        };
        let mut target = None;
        if let Some(primary) = item.worker {
            let approved = self.additional()?;
            if self.allowed()?.worker != Some(primary)
                || item.extras.iter().any(|id| !approved.contains(id))
            {
                return Ok(None);
            }
            for id in std::iter::once(primary).chain(item.extras.iter().copied()) {
                if free(Some(id))?
                    && self
                        .paired(id)?
                        .capacity()
                        .is_some_and(|info| info.available())
                {
                    target = Some(Target::Worker(id));
                    break;
                }
            }
        }
        if target.is_none()
            && item.local
            && !self.manager_only
            && free(None)?
            && Capacity::current(false).available()
        {
            target = Some(Target::Local);
        }
        Ok(target)
    }

    /// Reserve an eligible computer for one pending request. Return false when no
    /// slot is available. Report errors before starting any external work.
    pub(crate) fn run_waiting(&self) -> Result<bool> {
        let Some(item) = self.waiting()? else {
            return Ok(false);
        };
        let target = self.waiting_target(&item)?;
        let Some(target) = target else {
            return Ok(false);
        };
        let (job, rx) = self.reserve_request(item.scenario, target, None, Some(&item))?;
        let manager = self.clone();
        tokio::spawn(async move {
            if let Err(error) = manager.drive(job, rx).await {
                eprintln!("Could not finish queued check: {error}");
            }
        });
        Ok(true)
    }

    /// Transfer one request to history under the existing reservation lock.
    /// Reject stale requests and unapproved computers. Roll back both writes on failure.
    pub(super) fn promote(&self, item: &Waiting, job: &mut Job) -> Result<()> {
        self.require_allowed(item.local, item.worker)?;
        if !item.extras.is_empty() {
            let approved = self.additional()?;
            ensure!(
                !item.local
                    && item.worker.is_some()
                    && item.extras.iter().all(|id| approved.contains(id)),
                "The queued workers changed."
            );
        }
        ensure!(
            item.scenario == job.scenario
                && match job.worker_id {
                    Some(id) => item.worker == Some(id) || item.extras.contains(&id),
                    None => item.local && !self.manager_only,
                },
            "The queued computer changed."
        );
        job.sha.clone_from(&item.sha);
        job.branch = Some(item.branch.clone());
        job.repo_id = Some(item.repo);
        job.waiting_id = Some(item.id);
        job.local_wait = job.started.checked_sub(item.requested);
        let key = self.storage_key();
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let rows = tx.execute(
            "DELETE FROM waiting WHERE project=?1 AND body=?2",
            params![key, serde_json::to_string(item)?],
        )?;
        ensure!(rows == 1, "The request changed or was cancelled.");
        tx.execute(
            "INSERT INTO jobs(name,project,body) VALUES(?1,?2,?3)",
            params![job.name, key, serde_json::to_string(job)?],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    fn request() -> Waiting {
        Waiting {
            id: Uuid::new_v4(),
            scenario: Scenario::Project,
            worker: None,
            extras: vec![],
            local: true,
            branch: "main".into(),
            sha: "abc".into(),
            repo: 12,
            requested: now(),
        }
    }

    #[test]
    fn a_queued_pool_survives_restart_without_gaining_new_workers() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut m = fixture();
        m.manager_only = true;
        m.db = crate::database(&path).unwrap();
        let primary = m.computers.add_ready_worker();
        let second = m.computers.add_ready_worker();
        let third = m.computers.add_ready_worker();
        m.set_allowed(crate::placement::Allowed {
            local: false,
            worker: Some(primary),
        })
        .unwrap();
        let item = Waiting {
            local: false,
            worker: Some(primary),
            extras: vec![second],
            ..request()
        };
        assert!(m.store_waiting(&item).is_err());
        m.change_manual(primary, second, true).unwrap();
        m.set_paused(&primary.to_string(), true).unwrap();
        m.set_paused(&second.to_string(), true).unwrap();
        m.store_waiting(&item).unwrap();
        m.change_manual(primary, third, true).unwrap();
        m.db = crate::database(&path).unwrap();
        let saved = m.waiting().unwrap().unwrap();
        assert_eq!(saved.id, item.id);
        assert!(m.waiting_target(&saved).unwrap().is_none());
        assert!(
            m.reserve_request(saved.scenario, Target::Worker(third), None, Some(&saved))
                .is_err()
        );
        m.set_paused(&second.to_string(), false).unwrap();
        let target = m.waiting_target(&saved).unwrap().unwrap();
        let job = m
            .reserve_request(saved.scenario, target, None, Some(&saved))
            .unwrap()
            .0;
        assert_eq!(job.worker_id, Some(second));
        assert_eq!(job.waiting_id, Some(item.id));
        assert_eq!(job.sha, item.sha);
        assert!(m.waiting().unwrap().is_none());
        assert_eq!(m.jobs().unwrap().len(), 1);
        drop(m);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn revocation_cancels_only_affected_requests_and_cannot_revive_them() {
        let m = fixture();
        let primary = m.computers.add_ready_worker();
        let second = m.computers.add_ready_worker();
        m.set_allowed(crate::placement::Allowed {
            local: true,
            worker: Some(primary),
        })
        .unwrap();
        m.change_manual(primary, second, true).unwrap();
        let item = Waiting {
            local: false,
            worker: Some(primary),
            extras: vec![second],
            ..request()
        };
        assert!(
            m.store_waiting(&Waiting {
                local: true,
                ..item.clone()
            })
            .is_err()
        );
        m.store_waiting(&item).unwrap();
        m.change_manual(primary, second, false).unwrap();
        m.change_manual(primary, second, true).unwrap();
        assert!(m.waiting().unwrap().is_none());
        assert!(
            m.reserve_request(item.scenario, Target::Worker(second), None, Some(&item))
                .is_err()
        );
        let pinned = Waiting {
            extras: vec![],
            ..item
        };
        m.store_waiting(&pinned).unwrap();
        m.change_manual(primary, second, false).unwrap();
        assert_eq!(m.waiting().unwrap().unwrap().id, pinned.id);
        assert!(!serde_json::to_string(&pinned).unwrap().contains("extras"));
        assert!(m.jobs().unwrap().is_empty());
    }

    #[test]
    fn restart_keeps_waiting_work_and_cancel_is_scoped() {
        let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let item = request();
        {
            let mut m = fixture();
            m.db = crate::database(&path).unwrap();
            m.set_paused("local", true).unwrap();
            m.store_waiting(&item).unwrap();
            assert!(m.store_waiting(&request()).is_err());
            assert!(!m.run_waiting().unwrap());
            assert!(m.jobs().unwrap().is_empty());
            assert!(m.occupancy().unwrap().is_empty());
        }
        let mut m = fixture();
        m.db = crate::database(&path).unwrap();
        assert_eq!(m.waiting().unwrap().unwrap().id, item.id);
        let mut other = m.clone();
        other.project = "example/other".into();
        assert!(other.unqueue(item.id).is_err());
        assert!(other.waiting().unwrap().is_none());
        m.unqueue(item.id).unwrap();
        m.store_waiting(&request()).unwrap();
        assert!(m.unqueue(item.id).is_err());
        m.set_checks(false).unwrap();
        assert!(m.store_waiting(&item).is_err());
        m.set_checks(true).unwrap();
        assert!(m.waiting().unwrap().is_none());
        drop(other);
        drop(m);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn promotion_is_atomic_and_never_claims_a_cancelled_request() {
        let m = fixture();
        let item = request();
        m.store_waiting(&item).unwrap();
        let reserve = || m.reserve_request(item.scenario, Target::Local, None, Some(&item));
        m.db.lock().unwrap().execute_batch("CREATE TRIGGER reject_insert BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
        assert!(reserve().is_err());
        assert_eq!(m.waiting().unwrap().unwrap().id, item.id);
        assert!(m.active.lock().unwrap().is_empty());
        m.db.lock()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_insert;")
            .unwrap();
        m.unqueue(item.id).unwrap();
        assert!(reserve().is_err());
        m.store_waiting(&item).unwrap();
        let (mut job, _) = reserve().unwrap();
        assert_eq!(job.waiting_id, Some(item.id));
        assert_eq!(job.local_wait, Some(job.started - item.requested));
        assert_eq!(job.sha, item.sha);
        assert_eq!(job.repo_id, Some(item.repo));
        assert_eq!(job.branch, Some(item.branch.clone()));
        assert!(!job.automatic);
        assert!(m.waiting().unwrap().is_none());
        assert!(m.unqueue(item.id).is_err());
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        m.release(&job);
        assert!(reserve().is_err());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_new_revision_stops_the_request_before_guest_preparation() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut m = fixture();
        m.gh.use_test_server(listener.local_addr().unwrap().port());
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let head = calls.clone();
        let routes=Router::new()
            .route("/",get(||async {Json(json!({"private":true,"archived":false,"fork":false,"default_branch":"main","id":12}))}))
            .route("/commits/HEAD",get(move ||{
                let first=head.fetch_add(1,std::sync::atomic::Ordering::SeqCst)==0;
                async move {Json(json!({"sha":if first {"original"}else{"next"}}))}
            }))
            .route("/contents/.github/workflows/gitterup-check.yml",get(||async{crate::github::SOURCE}));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let id = Uuid::new_v4();
        m.computers = crate::link::pairing::Computers::new(
            Default::default(),
            Some(crate::link::Link::reported(id, true, 20, false)),
            None,
        );
        m.set_allowed(crate::placement::Allowed {
            local: true,
            worker: Some(id),
        })
        .unwrap();
        let item = m
            .enqueue(Scenario::Check, false, Some(id), vec![])
            .await
            .unwrap();
        assert_eq!(item.sha, "original");
        let (mut job, stop) = m
            .reserve_request(Scenario::Check, Target::Paired, None, Some(&item))
            .unwrap();
        let reason = m.execute(&mut job, stop).await.unwrap_err();
        assert!(reason.to_string().contains("project changed"));
        assert!(job.run_id.is_none() && job.runner_id.is_none());
        assert_eq!(job.stage, "checking");
        server.abort();
    }

    #[test]
    fn changed_pairing_cannot_inherit_the_request() {
        let mut m = fixture();
        let id = Uuid::new_v4();
        let mut item = request();
        item.worker = Some(id);
        let pair = |id| {
            crate::link::pairing::Computers::new(
                Default::default(),
                Some(crate::link::Link::reported(id, true, 20, false)),
                None,
            )
        };
        m.computers = pair(id);
        m.set_allowed(crate::placement::Allowed {
            local: true,
            worker: Some(id),
        })
        .unwrap();
        m.store_waiting(&item).unwrap();
        m.computers = pair(Uuid::new_v4());
        assert!(!m.run_waiting().unwrap());
        for target in [Target::Local, Target::Paired] {
            assert!(
                m.reserve_request(item.scenario, target, None, Some(&item))
                    .is_err()
            );
        }
        m.unqueue(item.id).unwrap();
    }
}
