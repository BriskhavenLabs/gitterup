//! Watch one explicitly enabled project's default branch. Collapse multiple updates
//! into the newest available revision and remember each claim across restarts.
use crate::{Job, Manager, Scenario};
use anyhow::{Context, Result, ensure};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Watch {
    version: Uuid,
    repo: u64,
    branch: String,
    worker: Option<Uuid>,
    computer: String,
    sha: String,
    warning: Option<String>,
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
                [&self.project],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.map(|s| serde_json::from_str(&s)).transpose()?)
    }
    fn write_watch(&self, w: &Watch) -> Result<()> {
        self.db.lock().unwrap().execute(
            "INSERT OR REPLACE INTO watches(project,body) VALUES(?1,?2)",
            rusqlite::params![self.project, serde_json::to_string(w)?],
        )?;
        Ok(())
    }
    /// Set the current tip as a baseline for future project checks. Reject an unavailable
    /// target, changed workflow, existing watch or concurrent job.
    pub(crate) async fn enable(&self, remote: bool) -> Result<()> {
        let (branch, sha, repo) = self.gh.inspect(Scenario::Project).await?;
        let lock = self.active.lock().unwrap();
        ensure!(
            lock.is_none() && self.watch()?.is_none(),
            "A check or automatic testing is already active"
        );
        let (worker, computer) = if remote {
            let w = self
                .computers
                .worker()
                .filter(|w| w.online())
                .context("Connect the selected computer first")?;
            (Some(w.id), w.name.clone())
        } else {
            (None, "This computer".into())
        };
        self.write_watch(&Watch {
            version: Uuid::new_v4(),
            repo,
            branch,
            worker,
            computer,
            sha,
            warning: None,
        })
    }
    /// Stop future checks for this project. Active jobs continue. Return persistence errors.
    pub(crate) fn disable(&self) -> Result<()> {
        let _guard = self.active.lock().unwrap();
        self.db
            .lock()
            .unwrap()
            .execute("DELETE FROM watches WHERE project=?1", [&self.project])?;
        Ok(())
    }
    fn warn(&self, version: Uuid, message: Option<&str>) -> Result<()> {
        let _lock = self.active.lock().unwrap();
        if let Some(mut w) = self.watch()?
            && w.version == version
            && w.warning.as_deref() != message
        {
            w.warning = message.map(String::from);
            self.write_watch(&w)?;
        }
        Ok(())
    }
    async fn poll(&self) -> Result<()> {
        if self.active.lock().unwrap().is_some() {
            return Ok(());
        }
        let Some(w) = self.watch()? else {
            return Ok(());
        };
        if let Some(id) = w.worker
            && !self
                .computers
                .worker()
                .is_some_and(|x| x.id == id && x.online())
        {
            return self.warn(
                w.version,
                Some("Waiting for the selected computer to reconnect."),
            );
        }
        let Ok((branch, sha, repo)) = self.gh.inspect(Scenario::Project).await else {
            return self.warn(
                w.version,
                Some("Couldn’t verify the project. Check GitHub access and the project workflow."),
            );
        };
        if repo != w.repo || branch != w.branch {
            return self.warn(w.version,Some("The project or its main branch changed. Review it before enabling checks again."));
        }
        self.warn(w.version, None)?;
        if sha == w.sha {
            return Ok(());
        }
        let (job, rx) = self.reserve(
            Scenario::Project,
            w.worker.is_some(),
            Some((w.version, sha)),
        )?;
        self.drive(job, rx).await?;
        Ok(())
    }
    /// Poll once per minute while the dashboard service is running. Log failures locally
    /// and return to polling without redispatching a previously claimed revision.
    pub(crate) async fn monitor(self) {
        loop {
            if let Err(e) = self.poll().await {
                eprintln!("Automatic check paused: {e}")
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
    /// Record a new automatic job and advance the matching setting in one transaction.
    /// The caller holds the job lock. Fail if the setting changed during polling.
    pub(crate) fn claim(&self, version: Uuid, sha: String, job: &mut Job) -> Result<()> {
        let mut w = self
            .watch()?
            .context("Automatic checks have been turned off")?;
        ensure!(
            w.version == version && w.sha != sha && w.worker == job.worker_id,
            "This change is no longer pending"
        );
        job.automatic = true;
        job.repo_id = Some(w.repo);
        job.branch = Some(w.branch.clone());
        job.sha = sha.clone();
        w.sha = sha;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO jobs(name,project,body) VALUES(?1,?2,?3)",
            rusqlite::params![job.name, job.project, serde_json::to_string(job)?],
        )?;
        tx.execute(
            "UPDATE watches SET body=?1 WHERE project=?2",
            rusqlite::params![serde_json::to_string(&w)?, job.project],
        )?;
        tx.commit()?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_claim_and_disable_are_scoped() {
        let mut m = crate::tests::fixture();
        assert!(m.watch().unwrap().is_none());
        let version = Uuid::new_v4();
        let w = Watch {
            version,
            repo: 1,
            branch: "main".into(),
            worker: None,
            computer: "Example".into(),
            sha: "one".into(),
            warning: None,
        };
        m.write_watch(&w).unwrap();
        let reserve = |m: &Manager, sha: &str| {
            m.reserve(Scenario::Project, false, Some((version, sha.into())))
        };
        assert!(reserve(&m, "one").is_err());
        let (mut job, _) = reserve(&m, "two").unwrap();
        assert!(job.automatic);
        assert_eq!(job.sha, "two");
        assert_eq!(m.watch().unwrap().unwrap().sha, "two");
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        *m.active.lock().unwrap() = None;
        assert!(reserve(&m, "two").is_err());
        let original = m.project.clone();
        m.project = "example/other".into();
        assert!(m.watch().unwrap().is_none());
        m.project = original;
        m.disable().unwrap();
        assert!(reserve(&m, "three").is_err());
        assert_eq!(m.jobs().unwrap().len(), 1);
    }
}
