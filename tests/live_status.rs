//! Exercise the command against a temporary manager with no GitHub access.
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Trial(Child, PathBuf);
impl Drop for Trial {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_dir_all(&self.1);
    }
}

#[test]
fn read_running_manager_without_credentials_or_writes() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let cli = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_gitterup"));
        c.arg("--data")
            .arg(&root)
            .env_remove("GITTERUP_PROJECT")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env_remove("GITTERUP_GH_USER");
        c
    };
    assert!(
        !cli()
            .args(["status", "--live"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!root.exists());
    let child = cli()
        .env("GH_TOKEN", "example-only")
        .args([
            "--project",
            "example/one,example/two",
            "serve",
            "--desktop",
            "--port",
            "0",
        ])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut trial = Trial(child, root.clone());
    for _ in 0..150 {
        if root.join("service.ready").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let address = fs::read_to_string(root.join("dashboard.url")).unwrap();
    let secret = address.split_once('#').unwrap().1;
    let original = fs::read(root.join("jobs.sqlite")).unwrap();
    let output = cli()
        .args(["--selected", "example/two", "status", "--live"])
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("example/two · manager connected"));
    assert!(text.contains("2 projects connected"));
    assert!(!text.contains(secret));
    assert!(output.stderr.is_empty());
    let denied = cli()
        .args(["--selected", "example/other", "status", "--live"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stderr).contains(secret));
    assert_eq!(original, fs::read(root.join("jobs.sqlite")).unwrap());
    let report = cli().args(["report", "--json"]).output().unwrap();
    assert!(report.status.success());
    let reports: Vec<serde_json::Value> = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(reports.len(), 2);
    assert!(
        reports
            .iter()
            .all(|r| r["days"] == 30 && r["groups"] == serde_json::json!([]))
    );
    let one = cli()
        .args(["--selected", "example/two", "report", "--days", "0"])
        .output()
        .unwrap();
    assert!(one.status.success());
    assert_eq!(
        String::from_utf8(one.stdout).unwrap(),
        "example/two · all history\n  No checks started.\n"
    );
    for args in [
        ["report", "--days", "3651"],
        ["--selected", "example/missing", "report"],
    ] {
        let denied = cli().args(args).output().unwrap();
        assert!(!denied.status.success() && denied.stdout.is_empty());
    }
    assert_eq!(original, fs::read(root.join("jobs.sqlite")).unwrap());
    let projects = cli().args(["repos", "list"]).output().unwrap();
    assert!(projects.status.success());
    assert_eq!(
        String::from_utf8(projects.stdout).unwrap(),
        "example/one\nexample/two\n"
    );
    let ambiguous = cli().args(["repos", "inspect"]).output().unwrap();
    assert!(!ambiguous.status.success());
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("--selected"));
    // Machines are shared across both projects. Check both views.
    let machines = |project: &str, args: &[&str], ok: bool| {
        let output = cli()
            .args(["--selected", project, "machines"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains(secret));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
        text
    };
    machines("example/two", &["drain", "unknown"], false);
    machines("example/missing", &["drain", "local"], false);
    assert!(machines("example/one", &["list"], true).contains("This computer · idle"));
    assert!(
        machines("example/one", &["drain", "local", "--timeout", "0"], true)
            .contains("drained and paused")
    );
    assert!(machines("example/two", &["list"], true).contains("This computer · paused"));
    for (args, reason) in [
        (vec!["run", "--live"], "Choose a project"),
        (
            vec![
                "--selected",
                "example/one",
                "run",
                "--live",
                "--scenario",
                "project",
            ],
            "Resume this computer",
        ),
        (
            vec![
                "--selected",
                "example/two",
                "run",
                "--live",
                "--on",
                "paired",
            ],
            "No paired computer",
        ),
        (
            vec![
                "--selected",
                "example/one",
                "run",
                "--live",
                "--scenario",
                "failure",
            ],
            "support only",
        ),
        (
            vec!["--project", "example/other", "run", "--live"],
            "Choose a connected project",
        ),
        (vec!["run", "--on", "either"], "--live"),
    ] {
        let result = cli().args(args).output().unwrap();
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success() && result.stdout.is_empty());
        assert!(
            message.contains(reason) && !message.contains(secret),
            "{message}"
        );
    }
    machines("example/two", &["resume", "local"], true);
    assert!(machines("example/one", &["list"], true).contains("This computer · idle"));
    trial.0.kill().unwrap();
    trial.0.wait().unwrap();
    let stale = cli().args(["status", "--live"]).output().unwrap();
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("manager is stopped"));
}
