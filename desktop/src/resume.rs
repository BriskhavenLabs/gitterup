//! Remember only the Mac role while the browser completes GitHub setup.
//! Registration and project files remain the source of truth for progress.
use super::{Role, manager};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

const MARKER: &str = "pending-manager-role";

/// Save the selected manager role under dir before a browser handoff.
/// Return a file error or reject a worker role. Never store a setup URL.
pub(super) fn remember(dir: &Path, role: Role) -> Result<()> {
    let value = match role {
        Role::Manager => "build",
        Role::ManagerOnly => "dashboard",
        Role::Worker => anyhow::bail!("Choose a manager role first."),
    };
    let tmp = dir.join(format!("{MARKER}-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(value.as_bytes())?;
    file.sync_all()?;
    fs::rename(tmp, dir.join(MARKER))?;
    Ok(())
}

/// Clear the role hint after the manager starts. A missing file is harmless.
/// Return other file errors without touching registrations or projects.
pub(super) fn finish(dir: &Path) -> Result<()> {
    match fs::remove_file(dir.join(MARKER)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => Ok(result?),
    }
}

/// Return a pending role only when the saved hint is valid and setup can
/// continue. Missing, unreadable or conflicting files suppress the shortcut.
pub(super) fn pending(dir: &Path) -> Option<Role> {
    let marker = dir.join(MARKER);
    if !marker.symlink_metadata().ok()?.is_file()
        || dir.join("worker-link.json").exists()
        || dir.join("setup-guest").exists()
        || !dir.join("app.json").is_file()
    {
        return None;
    }
    match fs::read_to_string(marker).ok()?.as_str() {
        "build" => Some(Role::Manager),
        "dashboard" => Some(Role::ManagerOnly),
        _ => None,
    }
}

/// Read connection progress for dir. Running means the local setup process
/// is still active. Return only the display login and flags, never credentials.
/// A malformed registration yields no login and keeps the account picker locked.
pub(super) fn progress(dir: &Path, running: bool) -> Value {
    let file = dir.join("app.json");
    let owner = fs::read(&file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|app| app["owner"]["login"].as_str().map(str::to_owned))
        .filter(|login| {
            !login.is_empty()
                && login.len() <= 39
                && login
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    json!({"owner":owner,"registered":file.is_file(),"connected":!running && dir.join("project.json").is_file(),"running":running})
}

/// Check a previously prepared Mac using the bundled manager. Return the
/// saved role or fail when prerequisites changed. Never install or start jobs.
pub(super) fn check(dir: &Path, source: &Path) -> Result<Role> {
    let role = pending(dir)
        .context("Choose how to use this Mac again. Your GitHub registration stays saved.")?;
    if role == Role::Manager {
        let output = manager(source, dir).arg("preflight").output()?;
        let info: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        ensure!(
            output.status.success()
                && info["template"] == true
                && info["cleanupPending"] == false
                && info["issue"].is_null(),
            "Choose Get started to check this Mac again. Your GitHub registration stays saved."
        );
    }
    Ok(role)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_progress_only_discloses_the_registration_login() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("gu-resume-{}", std::process::id()));
        fs::create_dir(&dir)?;
        assert!(remember(&dir, Role::Worker).is_err());
        remember(&dir, Role::ManagerOnly)?;
        assert!(pending(&dir).is_none());
        fs::write(
            dir.join("app.json"),
            br#"{"owner":{"login":"Example"},"private":"hidden"}"#,
        )?;
        assert!(check(&dir, Path::new("/unused"))? == Role::ManagerOnly);
        let state = progress(&dir, false);
        assert_eq!(
            state,
            json!({"connected":false,"registered":true,"running":false,"owner":"Example"})
        );
        fs::write(dir.join("project.json"), "hidden")?;
        assert_eq!(progress(&dir, true)["connected"], false);
        assert_eq!(progress(&dir, false)["connected"], true);
        remember(&dir, Role::Manager)?;
        assert!(pending(&dir) == Some(Role::Manager));
        assert!(check(&dir, Path::new("/usr/bin/false")).is_err());
        for blocker in ["worker-link.json", "setup-guest"] {
            fs::write(dir.join(blocker), "test")?;
            assert!(pending(&dir).is_none());
            fs::remove_file(dir.join(blocker))?;
        }
        fs::write(dir.join(MARKER), "unknown")?;
        assert!(pending(&dir).is_none());
        finish(&dir)?;
        assert!(pending(&dir).is_none());
        assert!(dir.join("project.json").exists() && dir.join("app.json").exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
