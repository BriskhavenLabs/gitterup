//! Remove or restore the current user's standard login item. Leave the app,
//! projects, pairing, job database, images and other services in place.
use super::{LABEL, Role, WORKER, root, same_service, service, update};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindowBuilder,
    menu::{Menu, MenuItem, MenuItemKind},
};

const SAVED: &str = "stopped-login.plist";
const WINDOW: &str = "login-settings";

/// Check for a saved login item in the given profile. Propagate file access errors.
pub(super) fn stopped(dir: &Path) -> Result<bool> {
    Ok(dir.join(SAVED).try_exists()?)
}

/// Add login and available installer controls to the Mac application menu. Return menu construction errors.
pub(super) fn menu(app: &AppHandle) -> Result<()> {
    let menu = Menu::default(app)?;
    let action = MenuItem::with_id(app, "login-settings", "Start at Login…", true, None::<&str>)?;
    if let Some(MenuItemKind::Submenu(first)) = menu.items()?.first() {
        first.insert(&action, 2)?;
        if crate::ubuntu::bundled(app).is_some() {
            let export = MenuItem::with_id(
                app,
                "ubuntu-installer",
                "Save Ubuntu Installer to Downloads",
                true,
                None::<&str>,
            )?;
            first.insert(&export, 3)?;
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id().as_ref() == "ubuntu-installer" {
            crate::ubuntu::export(app);
        }
        if event.id().as_ref() == WINDOW && window(app).is_err() {
            eprintln!("Could not open login settings.");
        }
    });
    Ok(())
}

/// Show the bundled login settings for this application. Return window errors.
pub(super) fn window(app: &AppHandle) -> Result<()> {
    if let Some(win) = app.get_webview_window(WINDOW) {
        win.show()?;
        win.set_focus()?;
    } else {
        WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html?login".into()))
            .title("GitterUp · Start at Login")
            .inner_size(620., 540.)
            .min_inner_size(380., 480.)
            .on_navigation(|url| url.scheme() == "tauri" && url.host_str() == Some("localhost"))
            .build()?;
    }
    Ok(())
}

fn backup_history(dir: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let folder = dir.join(format!("history-{stamp}"));
    fs::DirBuilder::new().mode(0o700).create(&folder)?;
    // SQLite's backup command includes committed changes even in journal mode.
    // No pairing files, dashboard links, logs or Keychain items go in the copy.
    let copy = Command::new("/usr/bin/sqlite3")
        .current_dir(&folder)
        .arg("-readonly")
        .arg(dir.join("jobs.sqlite"))
        .arg(".backup jobs.sqlite")
        .output()?;
    ensure!(
        copy.status.success(),
        "Could not back up the history. Check disk space and try again."
    );
    let check = Command::new("/usr/bin/sqlite3")
        .current_dir(&folder)
        .args(["-readonly", "jobs.sqlite", "PRAGMA integrity_check;"])
        .output()?;
    ensure!(
        check.status.success() && check.stdout == b"ok\n",
        "Could not verify the backup. The service is still running."
    );
    Ok(())
}

struct Login {
    dir: PathBuf,
    worker: bool,
    file: PathBuf,
    target: String,
    expected: Vec<u8>,
}

impl Login {
    fn current(dir: PathBuf, worker: bool, resume: bool) -> Result<Self> {
        ensure!(
            stopped(&dir)? == resume && dir.join("worker-link.json").try_exists()? == worker,
            "This installation changed. Reopen login settings."
        );
        let label = if worker { WORKER } else { LABEL };
        let file = dirs::home_dir()
            .context("Home folder unavailable")?
            .join("Library/LaunchAgents")
            .join(format!("{label}.plist"));
        let path = if resume {
            dir.join(SAVED)
        } else {
            file.clone()
        };
        ensure!(
            !path.is_symlink()
                && path.is_file()
                && !dir.join("bin").is_symlink()
                && !dir.join("bin/gitterup").is_symlink()
                && dir.join("bin/gitterup").is_file(),
            "This option requires a standard GitterUp login service."
        );
        let role = if worker {
            Role::Worker
        } else if same_service(&path, &service(&dir, Role::ManagerOnly)?)? {
            Role::ManagerOnly
        } else {
            Role::Manager
        };
        let expected = service(&dir, role)?;
        ensure!(
            same_service(&path, &expected)?,
            "Custom login settings were left unchanged."
        );
        Ok(Self {
            dir,
            worker,
            file,
            target: update::target(worker)?,
            expected,
        })
    }

    fn ready(&self) -> bool {
        update::ready(&self.dir, self.worker, &self.target).is_some()
    }

    fn stop(&self, backup: bool) -> Result<()> {
        let _gate = update::exclusive(&self.dir)?;
        ensure!(
            self.ready(),
            "Wait for the current service to start before removing it."
        );
        ensure!(
            !self.file.is_symlink() && same_service(&self.file, &self.expected)?,
            "The login settings changed. Reopen the app."
        );
        update::idle(&self.dir, self.worker)?;
        if backup && !self.worker {
            backup_history(&self.dir)?;
        }
        let saved = self.dir.join(SAVED);
        fs::hard_link(&self.file, &saved)
            .context("Could not save the login item. The service is still running.")?;
        let result = Command::new("/bin/launchctl")
            .args(["bootout", &self.target])
            .output();
        if !result.is_ok_and(|out| out.status.success()) {
            fs::remove_file(&saved)?;
            bail!("macOS could not stop this service. The login item is unchanged.");
        }
        fs::remove_file(&self.file)
            .context("Service stopped. Check Login Items before signing in again.")?;
        Ok(())
    }

    fn resume(&self) -> Result<()> {
        let _gate = update::exclusive(&self.dir)?;
        let saved = self.dir.join(SAVED);
        ensure!(
            !saved.is_symlink() && same_service(&saved, &self.expected)?,
            "The saved login settings changed."
        );
        let created = !self.file.try_exists()?;
        if !created {
            ensure!(
                !self.file.is_symlink() && same_service(&self.file, &self.expected)?,
                "Another service uses this login item. It was left unchanged."
            );
        } else {
            fs::create_dir_all(self.file.parent().context("Missing login folder")?)?;
            fs::hard_link(&saved, &self.file)?;
        }
        if !self.ready() {
            let domain = self
                .target
                .rsplit_once('/')
                .context("Missing login domain")?
                .0;
            let loaded = Command::new("/bin/launchctl")
                .args(["print", &self.target])
                .output()?
                .status
                .success();
            if !loaded {
                let result = Command::new("/bin/launchctl")
                    .args(["bootstrap", domain])
                    .arg(&self.file)
                    .output()?;
                if !result.status.success() {
                    if created {
                        fs::remove_file(&self.file)?;
                    }
                    bail!("Allow GitterUp in Login Items and try again.");
                }
            }
            for _ in 0..80 {
                if self.ready() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        ensure!(
            self.ready(),
            "The login item is installed. Check Login Items and retry when the service is ready."
        );
        fs::remove_file(saved)?;
        Ok(())
    }
}

/// Handle a confirmed login change from the local settings window only. Read
/// the requested action and role, return the current mode or a user-facing error.
#[tauri::command]
pub(super) async fn manage_login(
    window: tauri::WebviewWindow,
    action: String,
    worker: bool,
) -> Result<serde_json::Value, String> {
    if window.label() != WINDOW {
        return Err("Open login settings in the app.".into());
    }
    let app = window.app_handle().clone();
    if action == "cancel" {
        return window
            .close()
            .map(|_| serde_json::Value::Null)
            .map_err(|e| e.to_string());
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<serde_json::Value> {
        let dir = root()?;
        match action.as_str() {
            "inspect" => {
                let worker = dir.join("worker-link.json").is_file();
                let resume = stopped(&dir)?;
                Login::current(dir, worker, resume)?;
                Ok(serde_json::json!({"worker":worker,"resume":resume}))
            }
            "stop" | "backup_stop" => {
                Login::current(dir, worker, false)?.stop(action == "backup_stop")?;
                app.exit(0);
                Ok(serde_json::Value::Null)
            }
            "resume" => {
                Login::current(dir, worker, true)?.resume()?;
                app.restart()
            }
            _ => bail!("Unknown login action."),
        }
    })
    .await
    .map_err(|_| "Reopen login settings and retry.".to_string())?
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{install_binary, manager};
    use serde_json::{Value, json};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    struct Trial(Login, bool);
    impl Drop for Trial {
        fn drop(&mut self) {
            if self.1 {
                let _ = Command::new("/bin/launchctl")
                    .args(["bootout", &self.0.target])
                    .output();
            }
            let _ = fs::remove_dir_all(&self.0.dir);
        }
    }

    fn trial(role: Role) -> Trial {
        let worker = role == Role::Worker;
        let dir = std::env::temp_dir().join(format!(
            "gu-login-trial-{}-{}-{}",
            std::process::id(),
            role as u8,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let label = format!("app.gitterup.trial.{}.{}", std::process::id(), role as u8);
        let mut settings: Value = plist::from_bytes(&service(&dir, role).unwrap()).unwrap();
        settings["Label"] = json!(label);
        let mut expected = Vec::new();
        plist::to_writer_xml(&mut expected, &settings).unwrap();
        fs::write(dir.join(SAVED), &expected).unwrap();
        let file = dir.join("test.plist");
        let full = update::target(worker).unwrap();
        let domain = full.rsplit_once('/').unwrap().0;
        Trial(
            Login {
                dir,
                worker,
                file,
                target: format!("{domain}/{label}"),
                expected,
            },
            false,
        )
    }

    fn sql(dir: &Path, statement: &str) -> String {
        let out = Command::new("/usr/bin/sqlite3")
            .arg(dir.join("jobs.sqlite"))
            .arg(statement)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn refuse_replaced_login_files_and_concurrent_changes() {
        let trial = trial(Role::Worker);
        let item = &trial.0;
        fs::write(&item.file, b"unrelated").unwrap();
        assert!(item.resume().is_err());
        assert_eq!(fs::read(&item.file).unwrap(), b"unrelated");
        fs::remove_file(&item.file).unwrap();
        let lock = update::exclusive(&item.dir).unwrap();
        assert!(item.resume().is_err());
        assert!(!item.file.exists());
        drop(lock);
        fs::write(item.dir.join(SAVED), b"changed").unwrap();
        assert!(item.resume().is_err());
        assert!(!item.file.exists());
    }

    #[test]
    fn backup_is_private_and_contains_only_database() {
        let trial = trial(Role::Manager);
        let dir = &trial.0.dir;
        sql(
            dir,
            "CREATE TABLE sample (v); INSERT INTO sample VALUES (42);",
        );
        fs::write(dir.join("manager-link.json"), "private").unwrap();
        backup_history(dir).unwrap();
        let folder = history(dir).pop().unwrap();
        assert_eq!(
            fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(sql(&folder, "SELECT v FROM sample"), "42\n");
    }

    fn history(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("history-"))
            .map(|e| e.path())
            .collect()
    }

    #[test]
    #[ignore = "Uses disposable macOS services in a graphical login"]
    fn stop_and_restore_login_services() {
        let mut trials = Vec::new();
        for role in [Role::Manager, Role::ManagerOnly, Role::Worker] {
            let mut trial = trial(role);
            trial.1 = true;
            let item = &trial.0;
            let dir = &item.dir;
            let binary = install_binary(Path::new("../target/release/gitterup"), dir).unwrap();
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap();
            let keys = manager(&binary, dir)
                .args(["invite", "--listen", &port.to_string(), "--name", "Sample"])
                .output()
                .unwrap();
            assert!(keys.status.success());
            let key = if item.worker {
                fs::write(dir.join("worker-link.json"), keys.stdout).unwrap();
                fs::remove_file(dir.join("manager-link.json")).unwrap();
                dir.join("worker-link.json")
            } else {
                let sample = json!({"app":{"id":1,"slug":"sample","owner":{"login":"example"}},"installation":1,"project":"example/sample"});
                fs::write(dir.join("project.json"), sample.to_string()).unwrap();
                dir.join("manager-link.json")
            };
            let identity = fs::read(&key).unwrap();
            item.resume().unwrap();
            assert!(item.ready() && !stopped(dir).unwrap());
            if item.worker {
                fs::write(dir.join("assigned-guest"), "guest").unwrap();
            } else {
                sql(
                    dir,
                    r#"INSERT INTO jobs VALUES('test','example/sample','{"cleanup":"blocked"}');"#,
                );
            }
            assert!(item.stop(true).is_err());
            assert!(history(dir).is_empty() && item.ready());
            if item.worker {
                fs::remove_file(dir.join("assigned-guest")).unwrap();
            } else {
                sql(dir, r#"UPDATE jobs SET body='{"cleanup":"clean"}';"#);
            }
            item.stop(role != Role::ManagerOnly).unwrap();
            assert!(stopped(dir).unwrap() && !item.file.exists());
            assert!(!item.ready());
            assert!(trials.iter().all(|t: &Trial| t.0.ready()));
            let saved = history(dir);
            if role == Role::Manager {
                assert_eq!(saved.len(), 1);
                assert_eq!(sql(&saved[0], "SELECT count(*) FROM jobs"), "1\n");
            } else {
                assert!(saved.is_empty())
            }
            item.resume().unwrap();
            assert!(item.ready() && !stopped(dir).unwrap());
            assert!(same_service(&item.file, &item.expected).unwrap());
            assert!(fs::read(&key).unwrap() == identity);
            if !item.worker {
                assert_eq!(sql(dir, "SELECT count(*) FROM jobs"), "1\n");
            }
            trials.push(trial);
        }
    }
}
