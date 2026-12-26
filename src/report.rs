//! On-demand counts over saved attempts. No network calls, job logs or credentials.
use crate::{Job, Manager, Scenario, link::Architecture, software::Build};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Default)]
struct Timing {
    samples: u64,
    seconds: u64,
}

impl Timing {
    fn add(&mut self, seconds: Option<u64>) {
        if let Some(n) = seconds {
            self.samples += 1;
            self.seconds = self.seconds.saturating_add(n);
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Group {
    computer: String,
    id: Option<Uuid>,
    arch: Architecture,
    kind: String,
    #[serde(flatten)]
    counts: Counts,
    #[serde(default)]
    builds: Vec<BuildRow>,
    execution: Timing,
    local_wait: Timing,
    github_wait: Timing,
    preparation: Timing,
    cleanup: Timing,
}

#[derive(Serialize, Deserialize, Default)]
struct Counts {
    attempts: u64,
    passed: u64,
    failed: u64,
    stopped: u64,
    interrupted: u64,
    active: u64,
    blocked: u64,
    automatic: u64,
}

#[derive(Serialize, Deserialize)]
struct BuildRow {
    manager: Option<Build>,
    worker: Option<Build>,
    #[serde(flatten)]
    counts: Counts,
}

impl Counts {
    fn add(&mut self, j: &Job) {
        self.attempts += 1;
        self.automatic += u64::from(j.automatic);
        self.blocked += u64::from(j.cleanup == "blocked");
        if j.finished.is_none() {
            self.active += 1;
            return;
        }
        match j.result.as_deref() {
            Some("success") => self.passed += 1,
            Some("failure") => self.failed += 1,
            Some("cancelled") => self.stopped += 1,
            _ => self.interrupted += 1,
        }
    }
}

impl Group {
    fn add(&mut self, j: &Job) {
        self.counts.add(j);
        if j.finished.is_none() {
            return;
        }
        self.execution.add(j.execution_seconds);
        self.local_wait.add(j.local_wait);
        self.github_wait.add(j.github_wait);
        self.preparation.add(j.prepare_seconds);
        self.cleanup.add(j.cleanup_seconds);
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Report {
    pub(crate) project: String,
    pub(crate) days: u32,
    through: u64,
    groups: Vec<Group>,
}

/// Summarize this installation's selected project for the preceding days ending
/// at the supplied Unix second. Zero days means all history. Return a storage
/// or decoding error instead of publishing partial totals.
pub(crate) fn read(m: &Manager, days: u32, through: u64) -> Result<Report> {
    ensure!(days <= 3650, "Choose at most 3650 days");
    let start = if days == 0 {
        0
    } else {
        through.saturating_sub(u64::from(days) * 86400)
    };
    let db = m.db.lock().unwrap();
    let mut query = db.prepare(
        "SELECT body FROM jobs WHERE project=?1
        AND json_extract(body,'$.started') BETWEEN ?2 AND ?3 ORDER BY rowid DESC",
    )?;
    let mut rows = query.query(rusqlite::params![m.storage_key(), start, through])?;
    let mut groups = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let j: Job = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        let kind = match j.scenario {
            Scenario::Project => "Project tests",
            Scenario::Check => "Machine checks",
            Scenario::Failure | Scenario::Cancellation => "Diagnostics",
        };
        let key = (kind, j.worker_id, j.arch == Architecture::X64);
        let (group, builds) = groups.entry(key).or_insert_with(|| {
            (
                Group {
                    computer: j.worker_name.clone().unwrap_or_else(|| {
                        if j.worker_id.is_none() {
                            "This computer"
                        } else {
                            "Previous computer"
                        }
                        .into()
                    }),
                    id: j.worker_id,
                    arch: j.arch,
                    kind: kind.into(),
                    ..Default::default()
                },
                BTreeMap::new(),
            )
        });
        group.add(&j);
        builds
            .entry((j.manager_build.clone(), j.worker_build.clone()))
            .or_insert_with(Counts::default)
            .add(&j);
    }
    Ok(Report {
        project: m.project.clone(),
        days,
        through,
        groups: groups
            .into_values()
            .map(|(mut group, builds)| {
                group.builds = builds
                    .into_iter()
                    .map(|((manager, worker), counts)| BuildRow {
                        manager,
                        worker,
                        counts,
                    })
                    .collect();
                group
            })
            .collect(),
    })
}

impl Report {
    /// Format a compact report for the terminal from these counts. Never
    /// returns an error or includes raw log text.
    pub(crate) fn lines(&self) -> Vec<String> {
        let range = if self.days == 0 {
            "all history".into()
        } else if self.days == 1 {
            "last 24 hours".into()
        } else {
            format!("last {} days", self.days)
        };
        let mut out = vec![format!("{} · {range}", self.project)];
        if self.groups.is_empty() {
            out.push("  No checks started.".into());
        }
        for g in &self.groups {
            let id =
                g.id.map(|u| format!(" · {:.8}", u.to_string()))
                    .unwrap_or_default();
            out.push(format!("  {} · {}{id}", g.kind, g.computer));
            out.push(format!(
                "    {} passed · {} failed · {} stopped · {} interrupted · {} active",
                g.counts.passed,
                g.counts.failed,
                g.counts.stopped,
                g.counts.interrupted,
                g.counts.active
            ));
            if g.counts.blocked > 0 {
                out.push(format!("    Cleanup needed · {}", g.counts.blocked));
            }
            if g.execution.samples > 0 {
                out.push(format!(
                    "    {}s of job time · {} of {} finished checks measured",
                    g.execution.seconds,
                    g.execution.samples,
                    g.counts.attempts - g.counts.active
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_includes_old_attempts_and_keeps_missing_times_distinct_from_zero() {
        let m = crate::tests::fixture();
        let mut j = Job::new(&m.project, Scenario::Project);
        j.started = 86400;
        j.finished = Some(86404);
        j.detail = Some("private diagnostic".into());
        j.cleanup = "clean".into();
        j.result = Some("success".into());
        for i in 0..57 {
            j.name = format!("job-{i}");
            j.execution_seconds = (i < 3).then_some(i);
            m.save(&j).unwrap();
        }
        j.name = "older".into();
        j.started -= 1;
        j.result = Some("failure".into());
        j.cleanup = "blocked".into();
        m.save(&j).unwrap();
        j.name = "unrelated".into();
        j.project = "example/other".into();
        m.save(&j).unwrap();
        assert!(m.jobs().unwrap().len() < 58);
        let r = read(&m, 1, 172800).unwrap();
        let g = &r.groups[0];
        assert_eq!(
            (
                g.counts.attempts,
                g.counts.passed,
                g.execution.samples,
                g.execution.seconds
            ),
            (57, 57, 3, 3)
        );
        assert!(
            !serde_json::to_string(&r)
                .unwrap()
                .contains("private diagnostic")
        );
        let all = read(&m, 0, 172800).unwrap();
        let g = &all.groups[0];
        assert_eq!(
            (g.counts.attempts, g.counts.failed, g.counts.blocked),
            (58, 1, 1)
        );
    }

    #[test]
    fn distinguish_upgrades_without_backfilling_legacy_attempts() {
        let m = crate::tests::fixture();
        let mut j = Job::new(&m.project, Scenario::Project);
        j.result = Some("success".into());
        j.cleanup = "clean".into();
        j.finished = Some(j.started);
        let legacy = serde_json::to_value(&j).unwrap();
        assert!(legacy.get("manager_build").is_none());
        m.save(&j).unwrap();
        let build = |c: &str| {
            serde_json::from_value(serde_json::json!({
                "version":"0.1.0-dev","os":"linux","arch":"aarch64","sha256":c.repeat(64)
            }))
            .unwrap()
        };
        j.manager_build = Some(build("a"));
        for (name, c) in [("second", "b"), ("third", "b"), ("fourth", "c")] {
            j.name = name.into();
            j.worker_build = Some(build(c));
            if c == "c" {
                j.result = Some("failure".into());
            }
            m.save(&j).unwrap();
        }
        let report = read(&m, 0, crate::now()).unwrap();
        let group = &report.groups[0];
        assert_eq!((group.counts.attempts, group.counts.passed), (4, 3));
        assert_eq!(group.builds.len(), 3);
        assert!(group.builds[0].manager.is_none() && group.builds[0].worker.is_none());
        assert_eq!(group.builds[1].counts.passed, 2);
        assert_eq!(group.builds[2].counts.failed, 1);
        let mut old = serde_json::to_value(&report).unwrap();
        old["groups"][0].as_object_mut().unwrap().remove("builds");
        let decoded: Report = serde_json::from_value(old).unwrap();
        assert!(decoded.groups[0].builds.is_empty());
        assert_eq!(decoded.lines(), report.lines());
    }

    #[test]
    fn separate_same_named_workers_diagnostics_and_active_checks() {
        let m = crate::tests::fixture();
        for scenario in [Scenario::Failure, Scenario::Project, Scenario::Project] {
            let mut j = Job::new(&m.project, scenario);
            j.worker_id = Some(Uuid::new_v4());
            j.worker_name = Some("Shared".into());
            m.save(&j).unwrap();
        }
        let r = read(&m, 0, crate::now()).unwrap();
        assert_eq!(r.groups.len(), 3);
        assert!(
            r.groups
                .iter()
                .all(|g| g.counts.active == 1 && g.counts.passed == 0)
        );
        assert_eq!(r.groups[0].kind, "Diagnostics");
        assert!(read(&m, 3651, crate::now()).is_err());
    }
}
