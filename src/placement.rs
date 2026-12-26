//! Project-specific computer permissions. A pairing ID is never a display name.
use crate::{Manager, Target};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Allowed {
    pub(crate) local: bool,
    pub(crate) worker: Option<Uuid>,
}

impl Manager {
    /// Load the current project's allowed computers. Omit a removed pairing
    /// and the local slot on a dedicated manager. Return storage or format errors.
    pub(crate) fn allowed(&self) -> Result<Allowed> {
        let row = self
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT local,worker FROM project_computers WHERE project=?1",
                [self.storage_key()],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .unwrap_or((true, None));
        let worker = row.1.map(|id| Uuid::parse_str(&id)).transpose()?;
        Ok(Allowed {
            local: row.0 && !self.manager_only,
            worker: worker.filter(|id| self.paired(*id).is_ok()),
        })
    }

    /// Apply a permission change in a test with the current settings.
    /// Return any permission, identity or database error from the update.
    #[cfg(test)]
    pub(crate) fn set_allowed(&self, choice: Allowed) -> Result<()> {
        self.change_allowed(self.allowed()?, choice)
    }

    /// Save one project's exact computer choices if the previous selection still matches. Remove only incompatible
    /// future work. Return an error on a stale pairing or failed transaction.
    pub(crate) fn change_allowed(&self, previous: Allowed, choice: Allowed) -> Result<()> {
        let _guard = self.active.lock().unwrap();
        ensure!(
            previous == self.allowed()?,
            "Computer permissions changed. Reopen Manage projects to review them."
        );
        ensure!(
            !choice.local || !self.manager_only,
            "This manager cannot run checks locally."
        );
        if let Some(id) = choice.worker {
            self.paired(id)?;
        }
        if choice.worker != previous.worker
            && (choice.worker.is_some() || !self.additional()?.is_empty())
        {
            ensure!(
                !self
                    .jobs()?
                    .iter()
                    .any(|j| j.worker_id.is_some() && j.cleanup != "clean"),
                "Finish the current remote check and cleanup before switching computers."
            );
        }
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let key = self.storage_key();
        if previous.worker != choice.worker {
            tx.execute("DELETE FROM manual_workers WHERE project=?1", [&key])?;
        }
        let worker = choice.worker.map(|id| id.to_string());
        tx.execute(
            "INSERT INTO project_computers(project,local,worker) VALUES(?1,?2,?3)
            ON CONFLICT(project) DO UPDATE SET local=excluded.local,worker=excluded.worker",
            params![key, choice.local, worker],
        )?;
        // An “either” request needs both original permissions. Never silently
        // change its target, and never revive it when access is restored.
        tx.execute("DELETE FROM watches WHERE project=?1 AND (
            (NOT ?2 AND (json_extract(body,'$.worker') IS NULL OR json_extract(body,'$.either')=1))
            OR (json_extract(body,'$.worker') IS NOT NULL AND json_extract(body,'$.worker') IS NOT ?3))",
            params![key,choice.local,worker])?;
        tx.execute("DELETE FROM waiting WHERE project=?1 AND (
            (NOT ?2 AND json_extract(body,'$.local')=1)
            OR (json_extract(body,'$.worker') IS NOT NULL AND json_extract(body,'$.worker') IS NOT ?3))",
            params![key,choice.local,worker])?;
        tx.commit()?;
        Ok(())
    }

    /// Return the project's extra paired computers for one-time checks.
    /// Fail on a storage or identity decoding error.
    pub(crate) fn additional(&self) -> Result<Vec<Uuid>> {
        let Some(primary) = self.allowed()?.worker else {
            return Ok(vec![]);
        };
        let ids = {
            let db = self.db.lock().unwrap();
            let mut query = db.prepare("SELECT worker FROM manual_workers WHERE project=?1 AND primary_id=?2 ORDER BY worker")?;
            query
                .query_map(params![self.storage_key(), primary.to_string()], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut workers = Vec::new();
        for value in ids {
            let id = Uuid::parse_str(&value)?;
            if id != primary && self.computers.find(id).is_some() {
                workers.push(id);
            }
        }
        Ok(workers)
    }

    /// Grant or remove manual access for one worker under the displayed primary.
    /// Return a conflict for changed permissions, busy removal or offline enrollment,
    /// and propagate database errors.
    pub(crate) fn change_manual(&self, primary: Uuid, worker: Uuid, allow: bool) -> Result<()> {
        let _guard = self.active.lock().unwrap();
        self.require_allowed(false, Some(primary))?;
        ensure!(
            worker != primary && self.additional()?.contains(&worker) != allow,
            "Computer permissions changed. Review the project again."
        );
        if allow {
            ensure!(
                self.paired(worker)?.online(),
                "Reconnect this computer before allowing checks."
            );
            self.db.lock().unwrap().execute(
                "INSERT INTO manual_workers(project,primary_id,worker) VALUES(?1,?2,?3)",
                params![self.storage_key(), primary.to_string(), worker.to_string()],
            )?;
        } else {
            ensure!(
                !self
                    .jobs()?
                    .iter()
                    .any(|j| j.worker_id == Some(worker) && j.cleanup != "clean"),
                "Finish this check and cleanup before removing access."
            );
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            let key = self.storage_key();
            let id = worker.to_string();
            tx.execute(
                "DELETE FROM manual_workers WHERE project=?1 AND worker=?2",
                params![key, id],
            )?;
            // Revoking access must also invalidate any saved permission to
            // run on this computer, even if the operator grants it again.
            tx.execute(
                "DELETE FROM waiting WHERE project=?1 AND EXISTS (
                SELECT 1 FROM json_each(waiting.body,'$.extras') WHERE value=?2)",
                params![key, id],
            )?;
            tx.execute(
                "DELETE FROM watches WHERE project=?1 AND EXISTS (
                SELECT 1 FROM json_each(watches.body,'$.extras') WHERE value=?2)",
                params![key, id],
            )?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Pick an approved paired worker under the reservation lock, preferring
    /// the displayed primary. Return None if all workers are busy or unavailable,
    /// and an error on stale access or failed storage.
    pub(super) fn free_worker(
        &self,
        primary: Uuid,
        extras: &[Uuid],
        active: &std::collections::HashMap<Option<Uuid>, crate::Reservation>,
    ) -> Result<Option<Uuid>> {
        self.require_allowed(false, Some(primary))?;
        let approved = self.additional()?;
        ensure!(
            extras.iter().all(|id| approved.contains(id)),
            "The paired workers changed. Review the schedule."
        );
        let occupied = self.occupancy()?;
        let paused = self.paused()?;
        for id in std::iter::once(primary).chain(extras.iter().copied()) {
            let key = crate::computer_key(Some(id));
            if !active.contains_key(&Some(id))
                && !occupied.contains_key(&key)
                && !paused.contains(&key)
                && self
                    .computers
                    .find(id)
                    .and_then(|w| w.capacity())
                    .is_some_and(|c| c.available())
            {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// Verify every computer requested by a queue or scheduling action.
    /// Return a permission or storage error before any new reservation.
    pub(crate) fn require_allowed(&self, local: bool, worker: Option<Uuid>) -> Result<()> {
        let allowed = self.allowed()?;
        ensure!(
            (local || worker.is_some())
                && (!local || allowed.local)
                && (worker.is_none() || worker == allowed.worker),
            "Choose an allowed computer for this project under Manage projects."
        );
        Ok(())
    }

    /// Check a run target against the project's permissions. Return an error
    /// if the selected computer is unpaired, disallowed or cannot be verified.
    pub(crate) fn require_target(&self, target: &Target) -> Result<()> {
        match target {
            Target::Available(_) | Target::Fleet => {
                anyhow::bail!("Choose a fixed computer for automatic checks.")
            }
            Target::Local => self.require_allowed(true, None),
            Target::Paired => self.require_allowed(false, self.allowed()?.worker),
            Target::Worker(id) => self.require_allowed(false, Some(*id)),
            Target::Either(id) => self.require_allowed(true, Some(*id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Scenario,
        link::{Link, pairing::Computers},
        tests::fixture,
    };
    use serde_json::json;

    fn pair(m: &mut Manager, id: Uuid) {
        m.computers = Computers::new(
            Default::default(),
            Some(Link::reported(id, true, 40, false)),
            None,
        );
    }

    #[tokio::test]
    async fn replacement_cannot_receive_requests_for_an_earlier_pairing() {
        let mut m = fixture();
        let old = Uuid::new_v4();
        let new = Uuid::new_v4();
        pair(&mut m, new);
        m.set_allowed(Allowed {
            local: false,
            worker: Some(new),
        })
        .unwrap();
        assert!(
            m.reserve(Scenario::Check, Target::Worker(old), None)
                .is_err()
        );
        assert!(
            m.enable(Target::Worker(old), crate::watch::Trigger::Changes)
                .await
                .is_err()
        );
        assert!(m.jobs().unwrap().is_empty());
        assert!(m.watch().unwrap().is_none());
        let (job, _) = m
            .reserve(Scenario::Check, Target::Worker(new), None)
            .unwrap();
        assert_eq!(job.worker_id, Some(new));
    }

    #[tokio::test]
    async fn every_entry_point_requires_the_selected_computers() {
        let mut m = fixture();
        let id = Uuid::new_v4();
        pair(&mut m, id);
        assert!(m.start(Scenario::Project, true).is_err());
        assert!(
            m.reserve(Scenario::Project, Target::Either(id), None)
                .is_err()
        );
        assert!(
            m.enqueue(Scenario::Check, true, Some(id), vec![])
                .await
                .unwrap_err()
                .to_string()
                .contains("allowed computer")
        );
        assert!(
            m.enable(Target::Paired, crate::watch::Trigger::Changes)
                .await
                .unwrap_err()
                .to_string()
                .contains("allowed computer")
        );
        let previous = m.allowed().unwrap();
        m.set_allowed(Allowed {
            local: false,
            worker: Some(id),
        })
        .unwrap();
        assert!(m.change_allowed(previous, previous).is_err());
        assert!(m.start(Scenario::Check, false).is_err());
        assert!(
            m.reserve(Scenario::Project, Target::Either(id), None)
                .is_err()
        );
        let mut other = m.clone();
        other.project = "another/project".into();
        assert!(other.start(Scenario::Check, true).is_err());
        let (job, stop) = m.start(Scenario::Project, true).unwrap();
        m.set_allowed(previous).unwrap();
        assert!(!*stop.borrow());
        assert_eq!(m.occupancy().unwrap().len(), 1);
        m.cancel(&job.name).unwrap();
        assert!(*stop.borrow());
        // Model the end of the running check without launching a real guest.
        let mut finished = job;
        finished.result = Some("cancelled".into());
        m.finish(&mut finished).await.unwrap();
        m.release(&finished);
        assert!(m.occupancy().unwrap().is_empty());
        assert!(m.start(Scenario::Project, true).is_err());
    }

    #[test]
    fn compatible_work_survives_and_new_pairing_gets_no_access() {
        let file = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut m = fixture();
        let id = Uuid::new_v4();
        pair(&mut m, id);
        m.db = crate::database(&file).unwrap();
        let key = m.storage_key();
        {
            let db = m.db.lock().unwrap();
            // Simulate an older installation with a paired-only watch and
            // a separate queue request approved for either computer.
            db.execute_batch("DROP TABLE project_computers").unwrap();
            db.execute(
                "INSERT INTO watches VALUES(?1,?2)",
                params![key, json!({"worker":id,"either":false}).to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO waiting VALUES(?1,?2)",
                params![key, json!({"worker":id,"local":true}).to_string()],
            )
            .unwrap();
        }
        m.db = crate::database(&file).unwrap();
        assert_eq!(
            m.allowed().unwrap(),
            Allowed {
                local: true,
                worker: Some(id)
            }
        );
        m.set_allowed(Allowed {
            local: false,
            worker: Some(id),
        })
        .unwrap();
        assert!(m.waiting().unwrap().is_none());
        let watches = || {
            m.db.lock()
                .unwrap()
                .query_row("SELECT count(*) FROM watches", [], |r| r.get::<_, usize>(0))
                .unwrap()
        };
        assert_eq!(watches(), 1);
        m.set_allowed(Allowed {
            local: true,
            worker: None,
        })
        .unwrap();
        assert_eq!(watches(), 0);
        m.set_allowed(Allowed {
            local: false,
            worker: Some(id),
        })
        .unwrap();
        m.db = crate::database(&file).unwrap();
        assert_eq!(
            m.allowed().unwrap(),
            Allowed {
                local: false,
                worker: Some(id)
            }
        );
        pair(&mut m, Uuid::new_v4());
        assert_eq!(
            m.allowed().unwrap(),
            Allowed {
                local: false,
                worker: None
            }
        );
        assert!(
            m.set_allowed(Allowed {
                local: true,
                worker: Some(id)
            })
            .is_err()
        );
        assert!(m.start(Scenario::Check, true).is_err());
        drop(m);
        std::fs::remove_file(file).unwrap();
    }
}
