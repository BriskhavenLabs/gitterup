//! Replace only the background executable owned by a standard Mac installation.
use super::{LABEL, Role, WORKER, dashboard, same_service, service};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Return the login service name for the requested worker or manager role. Propagate account lookup errors.
pub(super) fn target(worker: bool) -> Result<String> {
    let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output()?.stdout)?;
    Ok(format!(
        "gui/{}/{}",
        uid.trim(),
        if worker { WORKER } else { LABEL }
    ))
}
fn running(target: &str) -> Option<u32> {
    let result = Command::new("/bin/launchctl")
        .args(["print", target])
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    let text = String::from_utf8(result.stdout).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("pid = ")?.parse().ok())
}
/// Return the process ID if the named login service and the data folder agree on the role and readiness. Return None on errors.
pub(super) fn ready(dir: &Path, worker: bool, target: &str) -> Option<u32> {
    let pid = running(target)?;
    let role = if worker { "worker" } else { "manager" };
    let marker = fs::read_to_string(dir.join("service.ready")).ok()?;
    (marker == format!("{role} {pid}") && (worker || dashboard(dir).is_ok())).then_some(pid)
}
fn installed(dir: &Path) -> PathBuf {
    dir.join("bin/gitterup")
}

/// Check whether the supplied folder and role belong to a standard installation. Propagate file and configuration errors.
pub(super) fn managed(dir: &Path, worker: bool) -> Result<bool> {
    let label = if worker { WORKER } else { LABEL };
    let plist = dirs::home_dir()
        .context("Home folder unavailable")?
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    let file = installed(dir);
    Ok(!plist.is_symlink()
        && plist.is_file()
        && !dir.join("bin").is_symlink()
        && !file.is_symlink()
        && file.is_file()
        && if worker {
            same_service(&plist, &service(dir, Role::Worker)?)?
        } else {
            same_service(&plist, &service(dir, Role::Manager)?)?
                || same_service(&plist, &service(dir, Role::ManagerOnly)?)?
        })
}

/// Return the installed role (true for worker) only when a managed service
/// differs from the bundled executable. Propagate file and configuration errors.
pub(super) fn pending(dir: &Path, source: &Path) -> Result<Option<bool>> {
    let worker = dir.join("worker-link.json").is_file();
    if !managed(dir, worker)? || fs::read(installed(dir))? == fs::read(source)? {
        return Ok(None);
    }
    Ok(Some(worker))
}

/// Reject unfinished work in the given manager or worker folder. Return database and file errors.
pub(super) fn idle(dir: &Path, worker: bool) -> Result<()> {
    let message = "Let all checks and cleanup finish before changing this service.";
    ensure!(!dir.join("assigned-guest").try_exists()?, message);
    ensure!(
        !dir.join("disconnecting").try_exists()?,
        "Finish disconnecting this Mac first."
    );
    if !worker {
        let rows=Command::new("/usr/bin/sqlite3").arg("-readonly").arg(dir.join("jobs.sqlite"))
            .arg("SELECT EXISTS(SELECT 1 FROM jobs WHERE json_extract(body,'$.cleanup') IS NOT 'clean');").output()?;
        ensure!(
            rows.status.success(),
            "Could not verify that all checks finished."
        );
        ensure!(rows.stdout == b"0\n", message);
    }
    Ok(())
}

fn restart(dir: &Path, worker: bool, target: &str, old: Option<u32>) -> Result<()> {
    let result = Command::new("/bin/launchctl")
        .args(["kickstart", "-k", target])
        .output()?;
    ensure!(
        result.status.success(),
        "macOS couldn’t restart the service."
    );
    for _ in 0..80 {
        if ready(dir, worker, target).is_some_and(|pid| Some(pid) != old) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("The background service did not become ready.")
}

/// Block new assignments and updates for this data folder until the returned
/// file is dropped. Return an error if another change is already in progress.
pub(super) fn exclusive(dir: &Path) -> Result<fs::File> {
    let gate = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("upgrade.lock"))?;
    gate.try_lock()
        .context("A check or another update is starting. Try again shortly.")?;
    Ok(gate)
}

fn replace(dir: &Path, source: &Path, worker: bool, target: &str) -> Result<()> {
    let _gate = exclusive(dir)?;
    let old = ready(dir, worker, target)
        .context("The current service can’t confirm a safe update. Keep the current version.")?;
    idle(dir, worker)?;
    let live = installed(dir);
    let folder = dir.join("bin");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let backup = folder.join(format!("gitterup-{stamp}.previous"));
    let stage = folder.join(format!("gitterup-{stamp}.new"));
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o700)
            .open(&stage)?;
        file.write_all(&fs::read(source)?)?;
        file.sync_all()?;
    }
    // A hard link preserves the exact working executable before the atomic rename.
    fs::hard_link(&live, &backup)?;
    fs::rename(stage, &live)?;
    if restart(dir, worker, target, Some(old)).is_err() {
        let failed = running(target);
        fs::rename(&backup, &live)
            .context("Could not restore the saved version. Keep the backup in the bin folder.")?;
        restart(dir, worker, target, failed)
            .context("The previous file was restored. Check Login Items and reopen GitterUp.")?;
        bail!("The update couldn’t start. The previous version is running again.");
    }
    Ok(())
}

/// Use this app's bundled service for the current role. Refuse custom services,
/// busy installations and unsupported builds. Return true for an updated worker.
pub(super) fn apply(dir: &Path, source: &Path) -> Result<bool> {
    let worker = pending(dir, source)?.context("This installation changed. Reopen GitterUp.")?;
    replace(dir, source, worker, &target(worker)?)?;
    Ok(worker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{install_binary, manager};
    use serde_json::{Value, json};
    use std::os::unix::fs::DirBuilderExt;

    struct Trial {
        dir: PathBuf,
        target: String,
    }
    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = Command::new("/bin/launchctl")
                .args(["bootout", &self.target])
                .output();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn sql(dir: &Path, statement: &str) -> String {
        let output = Command::new("/usr/bin/sqlite3")
            .arg(dir.join("jobs.sqlite"))
            .arg(statement)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn worker_update_waits_for_cleanup() {
        let dir = std::env::temp_dir().join(format!("gu-upgrade-busy-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("assigned-guest"), "sample").unwrap();
        assert!(idle(&dir, true).is_err());
        fs::remove_file(dir.join("assigned-guest")).unwrap();
        assert!(idle(&dir, true).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "Runs isolated macOS login services and a deliberate startup failure"]
    fn upgrade_login_services() {
        for worker in [false, true] {
            let dir =
                std::env::temp_dir().join(format!("gu-upgrade-{}-{worker}", std::process::id()));
            fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
            let source = dir.join("candidate");
            fs::copy("../target/release/gitterup", &source).unwrap();
            let binary = source.as_path();
            // A trusted earlier release exercises compatibility across revisions.
            // With no earlier build, still exercise same-version replacement.
            let previous = std::env::var_os("GITTERUP_TEST_PREVIOUS").map(PathBuf::from);
            let original = previous.as_deref().unwrap_or(binary);
            if previous.is_some() {
                assert!(
                    fs::read(original).unwrap() != fs::read(binary).unwrap(),
                    "Choose a different previous build"
                );
            }
            install_binary(original, &dir).unwrap();
            let sample = json!({"app":{"id":1,"slug":"sample","owner":{"login":"example"}},"installation":1,"project":"example/site"});
            // Generate loopback-only pairing data. A separate worker process is not required.
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap();
            let keys = manager(binary, &dir)
                .args(["invite", "--listen", &port.to_string(), "--name", "Sample"])
                .output()
                .unwrap();
            assert!(keys.status.success());
            let key = if worker {
                fs::write(dir.join("worker-link.json"), keys.stdout).unwrap();
                fs::remove_file(dir.join("manager-link.json")).unwrap();
                dir.join("worker-link.json")
            } else {
                fs::write(dir.join("project.json"), sample.to_string()).unwrap();
                dir.join("manager-link.json")
            };
            let identity = fs::read(&key).unwrap();
            let mut settings: Value = plist::from_bytes(
                &service(&dir, if worker { Role::Worker } else { Role::Manager }).unwrap(),
            )
            .unwrap();
            let label = format!("app.gitterup.test.upgrade.{}.{worker}", std::process::id());
            settings["Label"] = json!(label);
            let file = dir.join("test.plist");
            plist::to_file_xml(&file, &settings).unwrap();
            let full = target(worker).unwrap();
            let domain = full.rsplit_once('/').unwrap().0;
            let trial = Trial {
                dir: dir.clone(),
                target: format!("{domain}/{label}"),
            };
            assert!(
                Command::new("/bin/launchctl")
                    .args(["bootstrap", domain])
                    .arg(file)
                    .status()
                    .unwrap()
                    .success()
            );
            let find = || ready(&dir, worker, &trial.target);
            for _ in 0..100 {
                if find().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            let pid = find().expect("Temporary service did not start");
            let request_id = "7f5de731-6f61-42f1-bddb-473c7564584d";
            let request = json!({"id":request_id,"scenario":"project","worker":null,
                "local":true,"branch":"main","sha":"abcde12345","repo":42,"requested":1});
            let check_waiting = || {
                let output = manager(&installed(&dir), &dir)
                    .args(["queue", "show"])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "Could not read the temporary queue"
                );
                let text = String::from_utf8(output.stdout).unwrap();
                assert!(text.contains(request_id) && text.contains("This computer · paused"));
                assert_eq!(
                    sql(&dir, "SELECT body FROM waiting").trim(),
                    request.to_string()
                );
                assert_eq!(
                    sql(&dir, "SELECT count(*) FROM jobs WHERE name != 'test'"),
                    "0\n"
                );
            };
            if !worker {
                // Seed a paused request without obtaining a real GitHub credential.
                sql(
                    &dir,
                    &format!(
                        "BEGIN; INSERT INTO paused VALUES('local');
                  INSERT INTO waiting VALUES('app:1:1:0:example/site','{request}'); COMMIT;"
                    ),
                );
                check_waiting();
                sql(
                    &dir,
                    r#"INSERT INTO jobs VALUES('test','example/site','{"cleanup":"blocked"}');"#,
                );
                assert!(replace(&dir, binary, false, &trial.target).is_err());
                assert_eq!(find(), Some(pid));
                sql(&dir, r#"UPDATE jobs SET body='{"cleanup":"clean"}';"#);
            }
            replace(&dir, binary, worker, &trial.target).unwrap();
            assert_ne!(find().unwrap(), pid);
            if !worker {
                check_waiting();
            }
            if previous.is_some() {
                replace(&dir, original, worker, &trial.target).unwrap();
                assert!(fs::read(installed(&dir)).unwrap() == fs::read(original).unwrap());
                assert!(fs::read(&key).unwrap() == identity);
                if !worker {
                    check_waiting();
                }
                replace(&dir, binary, worker, &trial.target).unwrap();
            }
            if !worker {
                check_waiting();
                let broken = dir.join("failed-start");
                fs::write(&broken, b"#!/bin/sh\nexit 1\n").unwrap();
                let error = replace(&dir, &broken, false, &trial.target).unwrap_err();
                assert!(
                    error.to_string().contains("previous version is running"),
                    "{error:#}"
                );
                assert!(find().is_some());
                check_waiting();
                let cancel = manager(binary, &dir)
                    .args(["queue", "cancel", request_id])
                    .output()
                    .unwrap();
                assert!(cancel.status.success());
                assert_eq!(sql(&dir, "SELECT count(*) FROM waiting"), "0\n");
                assert_eq!(
                    sql(&dir, "SELECT count(*) FROM jobs WHERE name='test'"),
                    "1\n"
                );
                assert_eq!(
                    fs::read_to_string(dir.join("project.json")).unwrap(),
                    sample.to_string()
                );
            }
            assert!(fs::read(installed(&dir)).unwrap() == fs::read(binary).unwrap());
            assert!(fs::read(key).unwrap() == identity);
        }
    }
}
