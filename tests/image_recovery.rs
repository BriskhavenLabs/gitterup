//! Simulate the image update crash boundaries using a private Lima inventory.
//! No network, credentials, virtualization or registered machines are needed.
#![cfg(unix)]

use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn interrupted_updates_only_discard_unpublished_machines() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let cli = root.join("limactl");
    fs::write(
        &cli,
        r#"#!/bin/sh
set -eu
case "$1" in
  list) for name in "$LAB"/*.machine; do base=${name##*/}; echo "${base%.machine}"; done ;;
  delete)
    test "$2" = --force
    test ! -f "$LAB/busy" || exit 1
    /bin/rm "$LAB/$3.machine"
    echo "$3" >> "$LAB/removed"
    ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_gitterup"))
            .arg("--data")
            .arg(&root)
            .args(["image", "cleanup"])
            .env("PATH", &root)
            .env("LAB", &root)
            .env_remove("GITTERUP_IMAGE")
            .output()
            .unwrap()
            .status
            .success()
    };
    let active = "guimg-0000000000000001";
    let previous = "guimg-0000000000000002";
    let older = "guimg-0000000000000003";
    let candidate = "guimg-0000000000000004";
    let probe = "gu-aaaaaaaaaaaaaaaaaaaa";
    let released = [active, previous, older];
    let releases = released.map(|name| {
        json!({
            "name":name,"verified_at":1,"architecture":std::env::consts::ARCH,
            "source":{},"setup_sha256":"example","runner_version":"1.0.0",
            "cpus":3,"memory_gib":5,"disk_gib":36
        })
    });
    let registry = json!({"current":active,"previous":previous,"releases":releases}).to_string();
    let history = root.join("worker-images.json");
    fs::write(&history, &registry).unwrap();
    let pending = root.join("image-candidate");
    let marker = root.join("image-probe");
    for name in [
        active,
        previous,
        older,
        "gitterup-base",
        "unrelated",
        candidate,
        probe,
    ] {
        fs::write(root.join(format!("{name}.machine")), "").unwrap();
    }
    // A failed deletion must leave enough information for a later retry.
    fs::write(&pending, candidate).unwrap();
    fs::write(&marker, probe).unwrap();
    fs::write(root.join("busy"), "").unwrap();
    assert!(!run());
    assert!(pending.exists() && marker.exists());
    fs::remove_file(root.join("busy")).unwrap();
    assert!(run());
    assert!(!pending.exists() && !marker.exists());
    assert!(run());
    // Publication may have completed just before the process stopped.
    for name in released {
        fs::write(&pending, name).unwrap();
        assert!(run());
        assert!(!pending.exists());
    }
    for name in ["gitterup-base", "unrelated", "../invalid", probe] {
        fs::write(&pending, name).unwrap();
        assert!(!run());
    }
    assert_eq!(
        fs::read_to_string(root.join("removed")).unwrap(),
        format!("{probe}\n{candidate}\n")
    );
    assert_eq!(fs::read_to_string(history).unwrap(), registry);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_initial_download_does_not_claim_the_base_name() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let cli = root.join("limactl");
    // Like Lima, record the new machine before downloading its disk. The
    // download then fails, leaving a stopped machine that must be removed.
    fs::write(
        &cli,
        r#"#!/bin/sh
set -eu
case "$1" in
  list)
    for file in "$LAB"/*.machine; do
      if test -f "$file"; then name=${file##*/}; echo "${name%.machine}"; fi
    done ;;
  start)
    name=${3#--name=}
    echo "$name" >> "$LAB/attempts"
    echo "partial" > "$LAB/$name.machine"
    exit 1 ;;
  delete)
    test "$2" = --force
    test ! -f "$LAB/busy" || exit 1
    /bin/rm "$LAB/$3.machine" ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let preflight = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gitterup"))
            .arg("--data")
            .arg(&root)
            .arg("preflight")
            .args(args)
            .env("PATH", &root)
            .env("LAB", &root)
            .env("LIMA_HOME", &root)
            .output()
            .unwrap()
    };
    let attempt = || {
        let output = Command::new(env!("CARGO_BIN_EXE_gitterup"))
            .arg("--data")
            .arg(&root)
            .arg("init")
            .env("PATH", &root)
            .env("LAB", &root)
            .env("LIMA_HOME", &root)
            .env_remove("GITTERUP_IMAGE")
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    let base = root.join("gitterup-base.machine");
    let marker = root.join("setup-guest");
    let stale = "gu-aaaaaaaaaaaaaaaaaaaa";
    let partial = root.join(format!("{stale}.machine"));
    fs::write(&partial, "partial").unwrap();
    fs::write(&marker, stale).unwrap();
    let inspect = preflight(&[]);
    assert!(inspect.status.success());
    let report: serde_json::Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(report["cleanupPending"], true);
    assert!(!preflight(&["--cleanup", "--prepare"]).status.success());
    let lock = fs::File::create_new(root.join("manager.lock")).unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    assert!(!preflight(&["--cleanup"]).status.success());
    drop(lock);
    assert!(marker.exists() && partial.exists());
    fs::write(&marker, "gitterup-base").unwrap();
    fs::write(&base, "saved").unwrap();
    assert!(!preflight(&["--cleanup"]).status.success());
    assert_eq!(fs::read_to_string(&base).unwrap(), "saved");
    fs::remove_file(&base).unwrap();
    fs::write(&marker, stale).unwrap();
    fs::write(root.join("busy"), "").unwrap();
    assert!(!preflight(&["--cleanup"]).status.success());
    assert!(attempt().contains("Could not verify machine removal"));
    assert!(marker.exists() && partial.exists());
    fs::remove_file(root.join("busy")).unwrap();
    for _ in 0..2 {
        assert!(preflight(&["--cleanup"]).status.success());
        assert!(!marker.exists() && !partial.exists() && !root.join("attempts").exists());
    }
    fs::write(&partial, "partial").unwrap();
    fs::write(&marker, stale).unwrap();
    if fs2::available_space(&root).unwrap() >= 24 * 1024 * 1024 * 1024 {
        for _ in 0..2 {
            let error = attempt();
            assert!(
                error.contains("Could not download or start Ubuntu"),
                "{error}"
            );
            assert!(!marker.exists() && !base.exists() && !partial.exists());
        }
        let attempts = fs::read_to_string(root.join("attempts")).unwrap();
        let names: Vec<_> = attempts.lines().collect();
        assert_eq!(names.len(), 2);
        assert_ne!(names[0], names[1]);
        for name in names {
            assert!(name.starts_with("gu-"));
            assert!(!root.join(format!("{name}.machine")).exists());
        }
    } else {
        assert!(attempt().contains("Free 24 GiB"));
        assert!(!marker.exists() && !base.exists() && !partial.exists());
    }
    fs::write(&base, "saved").unwrap();
    assert!(attempt().contains("already exists"));
    assert_eq!(fs::read_to_string(&base).unwrap(), "saved");
    fs::remove_dir_all(root).unwrap();
}
