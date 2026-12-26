//! The first connection keeps its original location. Subsequent organizations
//! each have a registration and project list under their canonical login.
use crate::{
    Github,
    connection::{Registration, Selection},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// Hold the shared catalog writer lock until the returned file is dropped.
/// Fail if the root is unavailable or another setup is editing connections.
pub(crate) fn writer(root: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("connections.lock"))?;
    fs2::FileExt::try_lock_exclusive(&file).context("Finish the current GitHub setup first.")?;
    Ok(file)
}

/// Return whether login is a possible organization path component. No I/O or errors.
pub(crate) fn valid(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && !login.starts_with('-')
        && !login.ends_with('-')
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Find the setup folder for an optional organization. Reject unsafe names,
/// symbolic links and changes to the first connection during live enrollment.
pub(crate) fn folder(root: &Path, org: Option<&str>, adding: bool) -> Result<PathBuf> {
    let Some(org) = org else {
        return Ok(root.into());
    };
    ensure!(valid(org), "Enter just the GitHub organization name");
    let first = if root.join("app.json").exists() {
        let app: Registration = serde_json::from_slice(&fs::read(root.join("app.json"))?)?;
        app.owner.login
    } else if root.join("project.json").exists() {
        Selection::load(root)?.app.owner.login
    } else {
        ensure!(!adding, "Connect your first account first");
        return Ok(root.into());
    };
    if first.eq_ignore_ascii_case(org) {
        ensure!(!adding, "This account is already connected");
        return Ok(root.into());
    }
    ensure!(
        root.join("project.json").is_file(),
        "Finish the first account before adding another"
    );
    let parent = root.join("organizations");
    let dir = parent.join(org.to_ascii_lowercase());
    ensure!(
        !parent.is_symlink() && !dir.is_symlink(),
        "Invalid organization folder"
    );
    ensure!(
        !adding || !dir.join("project.json").exists(),
        "This organization is already connected"
    );
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Load every completed connection in this manager. Return one scoped client
/// per project and reject overlapping identities or mismatched registrations.
pub(crate) fn projects(root: &Path) -> Result<Vec<(String, Github)>> {
    catalog(root, None)
}

/// Check a pending selection in place of the saved one. Return an error if
/// saving it would mix registrations or make the manager unable to restart.
pub(crate) fn validate(root: &Path, dir: &Path, selection: &Selection) -> Result<()> {
    catalog(root, Some((dir, selection)))?;
    Ok(())
}

fn catalog(root: &Path, pending: Option<(&Path, &Selection)>) -> Result<Vec<(String, Github)>> {
    let mut folders = vec![(root.to_path_buf(), None)];
    let parent = root.join("organizations");
    if parent.exists() {
        ensure!(!parent.is_symlink(), "Invalid organizations folder");
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir()
                || (!entry.path().join("project.json").is_file()
                    && !pending.is_some_and(|(dir, _)| dir == entry.path()))
            {
                continue;
            }
            let name = entry
                .file_name()
                .into_string()
                .ok()
                .context("Invalid organization name")?;
            ensure!(valid(&name), "Invalid organization directory");
            folders.push((entry.path(), Some(name)));
        }
    }
    let mut owners = HashSet::new();
    let mut apps = HashSet::new();
    let mut installations = HashSet::new();
    let mut repos = HashSet::new();
    let mut names = HashSet::new();
    let mut projects = Vec::new();
    for (dir, expected) in folders {
        let selected = match pending {
            Some((path, selection)) if path == dir => selection.clone(),
            _ => Selection::load(&dir)?,
        };
        selected.app.check_storage()?;
        let owner = selected.app.owner.login.to_ascii_lowercase();
        ensure!(
            expected.as_ref().is_none_or(|e| e == &owner),
            "Organization folder does not match its registration"
        );
        ensure!(
            owners.insert(owner)
                && apps.insert(selected.app.id)
                && installations.insert(selected.installation),
            "Duplicate GitHub connection"
        );
        if dir.join("app.json").exists() {
            let registered: Registration =
                serde_json::from_slice(&fs::read(dir.join("app.json"))?)?;
            ensure!(
                registered.id == selected.app.id
                    && registered.owner.login == selected.app.owner.login,
                "GitHub registration changed. Reconnect the account."
            );
        }
        for name in std::iter::once(&selected.project).chain(&selected.additional) {
            ensure!(names.insert(name.to_ascii_lowercase()), "Duplicate project");
            let scoped = selected.scoped(name)?;
            if let Some(id) = scoped.ids.get(name) {
                ensure!(repos.insert(*id), "A repository belongs to two connections");
            } else {
                ensure!(expected.is_none(), "Missing repository identity");
            }
            projects.push((name.clone(), Github::installed(scoped)?));
        }
    }
    projects.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    Ok(projects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn independent_accounts_and_incomplete_setup() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let save = |dir: &Path, owner: &str, id: u64, installation: u64, repo: u64| {
            let name = format!("{owner}/same");
            let data = json!({"app":{"owner":{"login":owner},"id":id,"slug":"sample"},"project":name,"installation":installation,"ids":{name:repo}});
            fs::write(dir.join("project.json"), data.to_string()).unwrap();
        };
        save(&root, "Zeta", 1, 22, 111);
        assert!(folder(&root, Some("zeta"), true).is_err());
        assert!(folder(&root, Some("../escape"), true).is_err());
        let dir = folder(&root, Some("ALPHA"), true).unwrap();
        assert_eq!(projects(&root).unwrap().len(), 1);
        for (owner, id, installation, repo) in [
            ("other", 2, 33, 112),
            ("alpha", 1, 33, 112),
            ("alpha", 2, 22, 112),
            ("alpha", 2, 33, 111),
        ] {
            save(&dir, owner, id, installation, repo);
            assert!(projects(&root).is_err());
        }
        save(&dir, "Alpha", 2, 33, 112);
        let names: Vec<_> = projects(&root)
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["Alpha/same", "Zeta/same"]);
        assert_eq!(folder(&root, Some("alpha"), false).unwrap(), dir);
        assert!(folder(&root, Some("Alpha"), true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
