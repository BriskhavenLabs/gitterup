//! Change checks locally or extend one existing GitHub App installation.
use super::{App, Error, conflict};
use crate::{Github, Scenario, connection::Selection, organizations};
use anyhow::{Context, Result, ensure};
use axum::{Extension, Json, extract::Path, http::StatusCode};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ComputerChange {
    previous: crate::placement::Allowed,
    next: crate::placement::Allowed,
}

/// Save the selected project's computer permissions. Return no content or a
/// conflict if the worker changed or the database update failed.
pub(super) async fn computers(
    Extension(app): Extension<App>,
    Json(choice): Json<ComputerChange>,
) -> Result<StatusCode, Error> {
    app.manager
        .change_allowed(choice.previous, choice.next)
        .map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Set local check access for the selected project. Reject unknown actions
/// or storage failures. Active jobs remain available for cancellation and cleanup.
pub(super) async fn access(
    Extension(app): Extension<App>,
    Path(mode): Path<String>,
) -> Result<StatusCode, Error> {
    let enabled = match mode.as_str() {
        "enable" => true,
        "disable" => false,
        _ => return Err((StatusCode::BAD_REQUEST, "Choose enable or disable".into())),
    };
    app.manager.set_checks(enabled).map_err(conflict)?;
    if enabled {
        let _ = app.manager.enable_default_queue();
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    name: String,
    id: String,
}

struct Account {
    dir: PathBuf,
    selected: Selection,
}

impl Account {
    fn load(app: &App) -> Result<Self> {
        let root = app
            .connections
            .as_ref()
            .context("Connect a GitHub App first.")?;
        let project = &app.manager.project;
        let owner = project.split_once('/').context("Invalid project")?.0;
        let dir = organizations::folder(root, Some(owner), false)?;
        let selected = Selection::load(&dir)?;
        ensure!(
            !selected.ids.is_empty(),
            "Reconnect this account to confirm its project identities."
        );
        let gh = Github::installed(selected.scoped(project)?)?;
        ensure!(
            gh.storage_key(project) == app.manager.storage_key(),
            "Account changed. Restart GitterUp."
        );
        Ok(Self { dir, selected })
    }

    async fn discover(&self) -> Result<Vec<(String, u64)>> {
        let (installation, names) = self.selected.app.projects().await.map_err(|error| {
            anyhow::anyhow!(crate::github::Issue::warning(
                &error,
                "Check the GitHub App installation and try again."
            ))
        })?;
        self.available(installation, names)
    }

    fn available(
        &self,
        installation: u64,
        mut names: Vec<(String, u64)>,
    ) -> Result<Vec<(String, u64)>> {
        ensure!(
            installation == self.selected.installation,
            "GitHub access changed. Reconnect this account."
        );
        names.retain(|(name, id)| {
            !self
                .selected
                .ids
                .iter()
                .any(|(saved, old)| old == id || saved.eq_ignore_ascii_case(name))
        });
        Ok(names)
    }

    fn extend(&self, choice: &Choice, names: &[(String, u64)]) -> Result<Selection> {
        let (name, id) = names
            .iter()
            .find(|(n, i)| *n == choice.name && i.to_string() == choice.id)
            .context("Project access changed. Refresh the list.")?;
        let mut next = self.selected.clone();
        next.additional.push(name.clone());
        next.ids.insert(name.clone(), *id);
        next.scoped(name)?;
        Ok(next)
    }

    fn save(&self, app: &App, next: &Selection) -> Result<()> {
        let root = app.connections.as_ref().context("Missing connection")?;
        let _writer = organizations::writer(root)?;
        ensure!(
            serde_json::to_value(Selection::load(&self.dir)?)?
                == serde_json::to_value(&self.selected)?,
            "The project list changed. Refresh and try again."
        );
        organizations::validate(root, &self.dir, next)?;
        let temp = self.dir.join(uuid::Uuid::new_v4().to_string());
        fs::write(&temp, serde_json::to_vec(next)?)?;
        fs::rename(temp, self.dir.join("project.json"))?;
        app.add_projects(root, &next.app.owner.login)
    }
}

/// List projects not yet connected for this account. Return the complete sorted list
/// from GitHub or an error when the installation cannot be verified.
pub(super) async fn available(Extension(app): Extension<App>) -> Result<Json<Value>, Error> {
    let names = Account::load(&app)
        .map_err(conflict)?
        .discover()
        .await
        .map_err(conflict)?;
    Ok(Json(Value::Array(
        names
            .into_iter()
            .map(|(name, id)| json!({"name":name,"id":id.to_string()}))
            .collect(),
    )))
}

/// Add one explicitly chosen name and ID. Recheck GitHub access and the machine
/// workflow. Return the preview instead of saving if a workflow needs attention.
pub(super) async fn connect(
    Extension(app): Extension<App>,
    Json(choice): Json<Choice>,
) -> Result<Json<Value>, Error> {
    let pending = app.pending.try_lock().map_err(|_| {
        (
            StatusCode::CONFLICT,
            "Another connection is in progress.".into(),
        )
    })?;
    if pending.is_some() {
        return Err((
            StatusCode::CONFLICT,
            "Finish organization setup first.".into(),
        ));
    }
    let account = Account::load(&app).map_err(conflict)?;
    let names = account.discover().await.map_err(conflict)?;
    let next = account.extend(&choice, &names).map_err(conflict)?;
    let scoped = next.scoped(&choice.name).map_err(conflict)?;
    let id = scoped.ids[&choice.name];
    let review = Github::installed(scoped)
        .map_err(conflict)?
        .review(&choice.name, Scenario::Check, Some(id))
        .await
        .map_err(conflict)?;
    if review["state"] == "ready" {
        account.save(&app, &next).map_err(conflict)?;
    }
    Ok(Json(review))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scenario;
    use std::sync::{Arc, RwLock};

    #[test]
    fn live_additions_are_scoped_persisted_and_checked_against_stale_lists() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let data = json!({"app":{"owner":{"login":"demo"},"slug":"sample","id":1},"installation":10,
            "project":"demo/beta","ids":{"demo/beta":42}});
        fs::write(root.join("project.json"), data.to_string()).unwrap();
        let (project, gh) = organizations::projects(&root).unwrap().remove(0);
        let mut manager = crate::tests::fixture();
        manager.project = project;
        manager.gh = gh;
        let app = App {
            projects: Arc::new(RwLock::new(vec![manager.clone()])),
            manager,
            connections: Some(root.clone()),
            pending: Default::default(),
            image_task: Default::default(),
            macos_task: Default::default(),
            revision: Default::default(),
            desktop: false,
            host: "localhost".into(),
            secret: "test".into(),
        };
        let account = Account::load(&app).unwrap();
        assert!(account.available(11, vec![]).is_err());
        let allowed = account
            .available(
                10,
                vec![
                    ("demo/Alpha".into(), 11),
                    ("demo/BETA".into(), 77),
                    ("demo/renamed".into(), 42),
                ],
            )
            .unwrap();
        assert_eq!(allowed, vec![("demo/Alpha".into(), 11)]);
        let mut choice = Choice {
            name: "demo/Alpha".into(),
            id: "22".into(),
        };
        assert!(account.extend(&choice, &allowed).is_err());
        choice.id = "11".into();
        assert!(account.extend(&choice, &[]).is_err());
        let next = account.extend(&choice, &allowed).unwrap();
        let (mut job, _) = app.manager.start(Scenario::Check, false).unwrap();
        account.save(&app, &next).unwrap();
        assert!(account.save(&app, &next).is_err());
        let live = app.projects.read().unwrap();
        assert_eq!(live.len(), 2);
        assert_eq!(live[0].project, "demo/Alpha");
        assert_eq!(live[0].storage_key(), "app:1:10:11:demo/Alpha");
        assert!(live[0].jobs().unwrap().is_empty());
        assert!(live[0].watch().unwrap().is_some());
        assert!(live[0].start(Scenario::Check, false).is_err());
        assert_eq!(live[1].jobs().unwrap()[0].name, job.name);
        job.cleanup = "clean".into();
        app.manager.save(&job).unwrap();
        app.manager.release(&job);
        assert!(live[0].start(Scenario::Check, false).is_ok());
        assert_eq!(organizations::projects(&root).unwrap().len(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ManualChange {
    primary: uuid::Uuid,
    worker: uuid::Uuid,
    allow: bool,
}

/// Apply one manual worker permission to the selected project. Return no
/// content on success or a conflict for stale selections or storage errors.
pub(super) async fn manual(
    Extension(app): Extension<App>,
    Json(change): Json<ManualChange>,
) -> Result<StatusCode, Error> {
    app.manager
        .change_manual(change.primary, change.worker, change.allow)
        .map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
