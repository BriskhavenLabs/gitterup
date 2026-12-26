//! Read only summary fields for projects connected to this manager. No GitHub
//! requests and no job logs, revision IDs or registration details in the output.
use crate::{Active, Manager};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub(super) struct Project {
    name: String,
    disabled: bool,
    watching: bool,
    warning: bool,
    #[serde(rename = "accessWarning", skip_serializing_if = "Option::is_none")]
    access_warning: Option<String>,
    waiting: Option<Request>,
    #[serde(skip)]
    automatic: Option<Request>,
    #[serde(rename = "automaticIssue", skip_serializing_if = "Option::is_none")]
    automatic_issue: Option<String>,
    last: Option<Outcome>,
    work: Vec<Work>,
    alerts: Vec<&'static str>,
}

// Keep the displayed worker and the queue decision on the same report.
#[derive(Serialize)]
pub(super) struct Worker {
    pub(super) id: Uuid,
    name: String,
    online: bool,
    capacity: Option<crate::link::Capacity>,
}

impl From<crate::link::Link> for Worker {
    fn from(link: crate::link::Link) -> Self {
        Self {
            id: link.id,
            online: link.online(),
            capacity: link.capacity(),
            name: link.name,
        }
    }
}

impl Project {
    /// Flag a saved request or automatic schedule that cannot progress on any chosen
    /// computer. Use this snapshot's reports and pause state. No I/O or errors.
    pub(super) fn check_queue(
        &mut self,
        local: Option<&crate::link::Capacity>,
        workers: &[Worker],
        paused: &[String],
        occupied: impl Fn(&str) -> bool,
    ) {
        let problem = |key: &str, online: bool, report: Option<&crate::link::Capacity>| {
            if paused.iter().any(|p| p == key) {
                Some("Waiting for a paused computer to resume")
            } else if !online {
                Some("Waiting for the paired computer to reconnect")
            } else if occupied(key) {
                None
            } else {
                report.and_then(crate::link::Capacity::queue_warning)
            }
        };
        // Both kinds of request keep their exact pairing. If either allowed
        // computer can make progress, no intervention is needed.
        let reasons = |request: &Request, missing: &'static str| {
            let mut warnings = Vec::new();
            let mut progressing = false;
            for id in request
                .worker
                .into_iter()
                .chain(request.extras.iter().copied())
            {
                let Some(worker) = workers.iter().find(|w| w.id == id) else {
                    return vec![missing];
                };
                let Some(reason) =
                    problem(&id.to_string(), worker.online, worker.capacity.as_ref())
                else {
                    progressing = true;
                    continue;
                };
                if !warnings.contains(&reason) {
                    warnings.push(reason);
                }
            }
            if progressing {
                return Vec::new();
            }
            if request.local {
                let Some(reason) = problem("local", true, local) else {
                    return Vec::new();
                };
                if !warnings.contains(&reason) {
                    warnings.push(reason);
                }
            }
            warnings
        };
        if !self.disabled
            && let Some(schedule) = &self.automatic
        {
            // A paused computer can prevent a fresh scheduler warning.
            let issues = reasons(
                schedule,
                "Choose a paired computer again for automatic checks",
            );
            if !issues.is_empty() {
                self.automatic_issue = Some(issues.join(". "));
                if !self.warning {
                    self.alerts.push("Review automatic checks");
                }
                self.alerts.extend(issues);
            }
        }
        if let Some(request) = &self.waiting {
            for message in reasons(
                request,
                "Pairing changed. Cancel the waiting check and choose again",
            ) {
                if !self.alerts.contains(&message) {
                    self.alerts.push(message);
                }
            }
        }
    }

    /// Return whether a queued or automatic request allows this computer. No I/O or errors.
    pub(super) fn waiting_here(&self) -> bool {
        self.waiting.as_ref().is_some_and(|q| q.local)
            || self.automatic.as_ref().is_some_and(|q| q.local)
    }
}

#[derive(Serialize)]
struct Request {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    extras: Vec<Uuid>,
    local: bool,
    worker: Option<Uuid>,
}

#[derive(Serialize)]
struct Outcome {
    worker: Option<Uuid>,
    result: &'static str,
}

#[derive(Serialize)]
struct Work {
    worker: Option<Uuid>,
    stage: &'static str,
}

// Each lookup is indexed by the full authorization key. The latest *project*
// check is independent of machine diagnostics and of work still in progress.
const SQL:&str = "
SELECT p.key, disabled.project IS NOT NULL, json_extract(w.body,'$.warning') IS NOT NULL,
       json_extract(q.body,'$.local'), json_extract(q.body,'$.worker'),
       json_extract(last.body,'$.result'), json_extract(last.body,'$.worker_id'),
       active.name, json_extract(active.body,'$.stage'), json_extract(active.body,'$.cleanup'),
       json_extract(active.body,'$.worker_id'), w.project IS NOT NULL,
       json_extract(w.body,'$.worker'), json_extract(w.body,'$.either'),json_extract(q.body,'$.extras'),json_extract(w.body,'$.extras')
FROM json_each(?1) p
LEFT JOIN disabled_projects disabled ON disabled.project=p.value
LEFT JOIN watches w ON w.project=p.value
LEFT JOIN waiting q ON q.project=p.value
LEFT JOIN jobs last ON last.rowid=(
    SELECT rowid FROM jobs WHERE project=p.value AND json_extract(body,'$.scenario')='project'
    AND json_extract(body,'$.finished') IS NOT NULL ORDER BY rowid DESC LIMIT 1)
LEFT JOIN jobs active ON active.project=p.value AND json_extract(active.body,'$.cleanup') IS NOT 'clean'
ORDER BY p.key,active.rowid DESC";

/// Summarize the supplied catalog in its existing order. Overlay in-memory
/// recovery and save states. Propagate database and malformed record errors.
pub(super) fn read(catalog: &[Manager], reservations: &Active) -> anyhow::Result<Vec<Project>> {
    if catalog.is_empty() {
        return Ok(Vec::new());
    }
    let keys = catalog.iter().map(Manager::storage_key).collect::<Vec<_>>();
    let active = reservations.lock().unwrap();
    let db = catalog[0].db.lock().unwrap();
    let mut query = db.prepare_cached(SQL)?;
    let mut rows = query.query([serde_json::to_string(&keys)?])?;
    let mut projects = Vec::with_capacity(keys.len());
    while let Some(row) = rows.next()? {
        let i: usize = row.get(0)?;
        let worker = |column: usize| -> anyhow::Result<Option<Uuid>> {
            Ok(row
                .get::<_, Option<String>>(column)?
                .map(|v| Uuid::parse_str(&v))
                .transpose()?)
        };
        if projects.len() == i {
            let waiting = match row.get::<_, Option<bool>>(3)? {
                Some(local) => Some(Request {
                    local,
                    worker: worker(4)?,
                    extras: row
                        .get::<_, Option<String>>(14)?
                        .map(|v| serde_json::from_str(&v))
                        .transpose()?
                        .unwrap_or_default(),
                }),
                None => None,
            };
            let last = match row.get::<_, Option<String>>(5)? {
                Some(value) => Some(Outcome {
                    worker: worker(6)?,
                    result: match value.as_str() {
                        "success" => "passed",
                        "failure" => "failed",
                        "cancelled" => "stopped",
                        _ => "interrupted",
                    },
                }),
                None => None,
            };
            let automatic = if row.get::<_, bool>(11)? {
                let worker = worker(12)?;
                Some(Request {
                    extras: row
                        .get::<_, Option<String>>(15)?
                        .map(|v| serde_json::from_str(&v))
                        .transpose()?
                        .unwrap_or_default(),
                    local: worker.is_none() || row.get::<_, Option<bool>>(13)?.unwrap_or(false),
                    worker,
                })
            } else {
                None
            };
            let watching = automatic.is_some();
            projects.push(Project {
                automatic,
                automatic_issue: None,
                name: catalog[i].project.clone(),
                disabled: row.get(1)?,
                watching,
                warning: row.get(2)?,
                access_warning: catalog[i].gh.access_warning(),
                waiting,
                last,
                work: Vec::new(),
                alerts: Vec::new(),
            });
        }
        if let Some(name) = row.get::<_, Option<String>>(7)? {
            let worker = worker(10)?;
            let reservation = active
                .get(&worker)
                .filter(|r| r.job == name && r.project_key == keys[i]);
            let stage = row.get::<_, Option<String>>(8)?.unwrap_or_default();
            let blocked = row.get::<_, Option<String>>(9)?.as_deref() == Some("blocked");
            let stage = match stage.as_str() {
                _ if reservation.is_some_and(|r| r.saving) => "saving",
                "releasing" if !blocked => "releasing",
                _ if reservation.is_some_and(|r| r.stop.is_none()) => "cleaning",
                "reconnect" if blocked => "reconnect",
                _ if blocked => "blocked",
                "cleaning" => "cleaning",
                "queued" | "connecting" => "github",
                "running" => "running",
                "cancelling" => "stopping",
                "confirming" => "confirming",
                _ => "preparing",
            };
            projects[i].work.push(Work { worker, stage });
        }
    }
    // Send only fixed messages, never a workflow's output or a raw API error.
    for project in &mut projects {
        for item in &project.work {
            let message = match item.stage {
                "saving" => "Cannot save a result",
                "blocked" => "Cleanup needs attention",
                "reconnect" => "Reconnect the computer to finish cleanup",
                _ => continue,
            };
            if !project.alerts.contains(&message) {
                project.alerts.push(message);
            }
        }
        if project.access_warning.is_some() {
            project.alerts.push("GitHub access check failed");
        }
        if project.warning {
            project.alerts.push("Review automatic checks");
        }
        match project.last.as_ref().map(|last| last.result) {
            Some("failed") => project.alerts.push("Last project test failed"),
            Some("interrupted") => project.alerts.push("Last project test was interrupted"),
            _ => (),
        }
    }
    Ok(projects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Job, Scenario};
    use serde_json::json;

    #[test]
    fn automatic_alerts_track_current_capacity_even_before_a_job_is_queued() {
        let m = crate::tests::fixture();
        let id = Uuid::new_v4();
        let check = |worker: Option<Uuid>,
                     either: bool,
                     paused: Vec<String>,
                     online: bool,
                     free: u64,
                     occupied: bool| {
            m.db.lock()
                .unwrap()
                .execute(
                    "INSERT OR REPLACE INTO watches VALUES(?1,?2)",
                    [
                        m.storage_key(),
                        json!({"worker":worker,"either":either}).to_string(),
                    ],
                )
                .unwrap();
            let mut p = read(std::slice::from_ref(&m), &m.active)
                .unwrap()
                .pop()
                .unwrap();
            assert_eq!(p.waiting_here(), worker.is_none() || either);
            let paired = crate::link::Link::reported(id, online, free, false);
            let here = crate::link::Link::reported(Uuid::new_v4(), true, 30, false);
            p.check_queue(here.capacity().as_ref(), &[paired.into()], &paused, |_| {
                occupied
            });
            assert_eq!(p.automatic_issue.is_none(), p.alerts.is_empty());
            p.alerts
        };
        let paused = vec!["local".to_string()];
        assert_eq!(
            check(None, false, paused.clone(), true, 30, false),
            [
                "Review automatic checks",
                "Waiting for a paused computer to resume"
            ]
        );
        assert!(check(None, false, vec![], false, 0, false).is_empty());
        assert!(check(Some(id), true, vec![], false, 0, false).is_empty());
        assert!(check(Some(id), true, paused.clone(), true, 30, false).is_empty());
        assert!(!check(Some(id), true, paused, false, 0, false).is_empty());
        assert!(!check(Some(id), false, vec![], false, 0, false).is_empty());
        assert!(!check(Some(id), false, vec![], true, 14, false).is_empty());
        assert!(check(Some(id), false, vec![], true, 14, true).is_empty());
        assert!(!check(Some(Uuid::new_v4()), true, vec![], true, 30, false).is_empty());
        assert!(check(Some(id), false, vec![], true, 30, false).is_empty());
    }

    #[test]
    fn queue_alerts_follow_the_exact_pairing_and_clear_when_either_computer_can_progress() {
        let m = crate::tests::fixture();
        let id = Uuid::new_v4();
        let check = |local: bool,
                     online: bool,
                     free: u64,
                     busy: bool,
                     paused: Vec<String>,
                     occupied: bool| {
            let mut projects = read(std::slice::from_ref(&m), &m.active).unwrap();
            let p = &mut projects[0];
            p.waiting = Some(Request {
                extras: vec![],
                local,
                worker: Some(id),
            });
            let other = crate::link::Link::reported(Uuid::new_v4(), true, 30, false);
            let paired = crate::link::Link::reported(id, online, free, busy);
            let here = crate::link::Link::reported(Uuid::new_v4(), true, 30, false);
            p.check_queue(
                here.capacity().as_ref(),
                &[other.into(), paired.into()],
                &paused,
                |_| occupied,
            );
            projects.pop().unwrap().alerts
        };
        assert_eq!(
            check(false, false, 0, false, vec![], false),
            ["Waiting for the paired computer to reconnect"]
        );
        assert!(check(true, false, 0, false, vec![], false).is_empty());
        assert_eq!(
            check(true, false, 0, false, vec!["local".into()], false).len(),
            2
        );
        assert_eq!(
            check(
                true,
                true,
                30,
                false,
                vec!["local".into(), id.to_string()],
                false
            )
            .len(),
            1
        );
        assert_eq!(
            check(false, true, 14, false, vec![], false),
            ["Waiting for 15 GiB free on the build drive"]
        );
        assert!(check(false, true, 15, false, vec![], false).is_empty());
        assert!(check(false, true, 14, true, vec![], false).is_empty());
        assert!(check(false, true, 14, false, vec![], true).is_empty());
    }

    #[test]
    fn project_checks_do_not_mix_with_diagnostics_or_other_installations() {
        let m = crate::tests::fixture();
        let mut other = m.clone();
        other.project = "other/project".into();
        let catalog = vec![m.clone(), other.clone()];
        let mut job = Job::new(&m.project, Scenario::Project);
        job.result = Some("failure".into());
        job.detail = Some("private message".into());
        job.sha = "private revision".into();
        job.finished = Some(100);
        job.cleanup = "clean".into();
        m.save(&job).unwrap();
        for _ in 0..55 {
            let mut diagnostic = Job::new(&m.project, Scenario::Check);
            diagnostic.result = Some("success".into());
            diagnostic.finished = Some(101);
            diagnostic.cleanup = "clean".into();
            m.save(&diagnostic).unwrap();
        }
        m.db.lock().unwrap().execute("INSERT INTO jobs VALUES('prior','app:99:9:9:example/project',?1)",[json!({"scenario":"project","finished":102,"result":"success","cleanup":"clean"}).to_string()]).unwrap();
        let overview = read(&catalog, &m.active).unwrap();
        assert_eq!(overview[0].last.as_ref().unwrap().result, "failed");
        assert!(overview[1].last.is_none());
        assert_eq!(overview[0].alerts, ["Last project test failed"]);
        assert!(overview[1].alerts.is_empty());
        let single = read(&catalog[..1], &m.active).unwrap();
        assert_eq!(single[0].alerts, overview[0].alerts);
        let history = m.jobs().unwrap();
        assert_eq!(history.len(), 51);
        assert_eq!(history.last().unwrap().name, job.name);
        assert!(
            !serde_json::to_string(&overview)
                .unwrap()
                .contains("private")
        );
        let mut next = Job::new(&m.project, Scenario::Project);
        next.finished = Some(104);
        next.cleanup = "clean".into();
        next.result = Some("success".into());
        m.save(&next).unwrap();
        other.set_checks(false).unwrap();
        let updated = read(&catalog, &m.active).unwrap();
        assert_eq!(updated[0].last.as_ref().unwrap().result, "passed");
        assert!(!updated[0].disabled && updated[1].disabled);
    }

    #[test]
    fn a_ready_extra_worker_prevents_a_false_queue_warning() {
        let m = crate::tests::fixture();
        let primary = Uuid::new_v4();
        let second = Uuid::new_v4();
        m.db.lock()
            .unwrap()
            .execute(
                "INSERT INTO waiting VALUES(?1,?2)",
                [
                    m.storage_key(),
                    json!({"worker":primary,"local":false,"extras":[second]}).to_string(),
                ],
            )
            .unwrap();
        let workers = [
            Worker::from(crate::link::Link::reported(primary, false, 30, false)),
            Worker::from(crate::link::Link::reported(second, true, 30, false)),
        ];
        let mut view = read(std::slice::from_ref(&m), &m.active).unwrap();
        view[0].check_queue(None, &workers, &[], |_| false);
        assert!(view[0].alerts.is_empty());
        view[0].check_queue(None, &workers, &[second.to_string()], |_| false);
        assert_eq!(view[0].alerts.len(), 2);
    }

    #[test]
    fn concurrent_work_and_cleanup_stay_visible_together() {
        let m = crate::tests::fixture();
        let mut other = m.clone();
        other.project = "another/site".into();
        let catalog = vec![m.clone(), other];
        let (local, _) = m.start(Scenario::Check, false).unwrap();
        let mut remote = Job::new(&m.project, Scenario::Project);
        remote.worker_id = Some(Uuid::new_v4());
        remote.stage = "reconnect".into();
        remote.cleanup = "blocked".into();
        remote.finished = Some(10);
        remote.result = Some("success".into());
        m.save(&remote).unwrap();
        let db = m.db.lock().unwrap();
        db.execute(
            "INSERT INTO waiting VALUES(?1,?2)",
            [
                m.storage_key(),
                json!({"worker":remote.worker_id,"local":true,"sha":"private"}).to_string(),
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO watches VALUES(?1,?2)",
            [m.storage_key(), json!({"warning":"private"}).to_string()],
        )
        .unwrap();
        drop(db);
        m.active.lock().unwrap().get_mut(&None).unwrap().saving = true;
        let list = read(&catalog, &m.active).unwrap();
        let row = &list[0];
        assert_eq!(row.work.len(), 2);
        assert_eq!(row.work[0].stage, "reconnect");
        assert_eq!(row.work[0].worker, remote.worker_id);
        assert_eq!(row.work[1].stage, "saving");
        assert!(row.warning && row.waiting_here());
        assert_eq!(
            row.alerts,
            [
                "Reconnect the computer to finish cleanup",
                "Cannot save a result",
                "Review automatic checks"
            ]
        );
        assert!(list[1].work.is_empty() && !list[1].warning && !list[1].waiting_here());
        assert!(!serde_json::to_string(&list).unwrap().contains("private"));
        m.release(&local);
    }

    #[test]
    fn large_catalog_uses_indexed_lookups() {
        let m = crate::tests::fixture();
        let catalog = (0..500)
            .map(|i| Manager {
                project: format!("sample/item-{i}"),
                ..m.clone()
            })
            .collect::<Vec<_>>();
        let db = m.db.lock().unwrap();
        let plan = db
            .prepare(&format!("EXPLAIN QUERY PLAN {SQL}"))
            .unwrap()
            .query_map(["[]"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n");
        assert!(
            plan.contains("jobs_latest_project") && plan.contains("jobs_unfinished"),
            "{plan}"
        );
        drop(db);
        assert_eq!(read(&catalog, &m.active).unwrap().len(), 500);
    }
}
