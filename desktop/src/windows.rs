//! Native Windows desktop UI, System Tray icon, and hidden background worker supervision.
//! Uses `CREATE_NO_WINDOW` on all child processes so no console window ever flashes on the desktop.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    image::Image,
    menu::{MenuBuilder, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TRAY_ID: &str = "gitterup-tray";
const DEFAULT_ROOT: &str = r"C:\GitterUp";

/// Resolve the active GitterUp data directory on Windows.
/// Honors `GITTERUP_DATA`, then prefers whichever location already holds a saved
/// pairing (`C:\GitterUp` or `%LOCALAPPDATA%\gitterup`), then `C:\GitterUp` if
/// `base.vhdx` exists there, and finally `%LOCALAPPDATA%\gitterup`.
pub(crate) fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("GITTERUP_DATA").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let standard = PathBuf::from(DEFAULT_ROOT);
    if standard.join("worker-link.json").is_file() || standard.join("worker.json").is_file() {
        return Ok(standard);
    }
    let local_app = dirs::data_local_dir()
        .context("Cannot open LocalAppData")?
        .join("gitterup");
    if local_app.join("worker-link.json").is_file() {
        return Ok(local_app);
    }
    if standard.join("base.vhdx").is_file() {
        return Ok(standard);
    }
    Ok(local_app)
}

fn base_vhdx_path() -> PathBuf {
    std::env::var_os("GITTERUP_WINDOWS_BASE_VHDX")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_ROOT).join("base.vhdx"))
}

fn work_root_path() -> PathBuf {
    std::env::var_os("GITTERUP_WINDOWS_WORK_ROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_ROOT).join("work"))
}

fn credential_path() -> PathBuf {
    std::env::var_os("GITTERUP_WINDOWS_CREDENTIAL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_ROOT).join("guest-credential.xml"))
}

fn switch_name() -> String {
    std::env::var("GITTERUP_WINDOWS_SWITCH")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "Default Switch".into())
}

/// Build a hidden Windows `Command` with `CREATE_NO_WINDOW` and GitHub tokens removed.
fn hidden_cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GITTERUP_PROJECT")
        .env_remove("GITTERUP_GH_USER")
        .env_remove("GITTERUP_IMAGE")
        .stdin(Stdio::null());
    cmd
}

/// Locate the CLI `gitterup.exe` worker under `bin\gitterup.exe` (next to this desktop
/// binary, in Tauri resources, or in `C:\GitterUp\bin\gitterup.exe`). Explicitly skips
/// any path matching the running desktop executable so case-insensitive NTFS cannot cause self-spawn.
fn worker_binary(app: &AppHandle) -> Result<PathBuf> {
    let self_exe = std::env::current_exe()
        .ok()
        .and_then(|p| fs::canonicalize(&p).ok().or(Some(p)));
    let is_self = |candidate: &Path| {
        let Some(ref current) = self_exe else {
            return false;
        };
        let resolved = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
        resolved
            .to_string_lossy()
            .eq_ignore_ascii_case(&current.to_string_lossy())
    };
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("bin").join("gitterup.exe"));
        candidates.push(
            dir.join("..")
                .join("..")
                .join("target")
                .join("release")
                .join("gitterup.exe"),
        );
    }
    if let Ok(res) = app.path().resource_dir() {
        candidates.push(res.join("bin").join("gitterup.exe"));
    }
    candidates.push(PathBuf::from(DEFAULT_ROOT).join("bin").join("gitterup.exe"));
    for path in candidates {
        if path.is_file() && !is_self(&path) {
            return Ok(path);
        }
    }
    bail!("Could not find bin\\gitterup.exe next to GitterUp or in C:\\GitterUp\\bin.")
}

/// Locate `Invoke-WorkerGuest.ps1` via env override, next to the desktop binary,
/// in Tauri resources, or in `C:\GitterUp`.
fn guest_script_path(app: &AppHandle) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GITTERUP_WINDOWS_SCRIPT").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("Invoke-WorkerGuest.ps1"));
        candidates.push(dir.join("windows").join("Invoke-WorkerGuest.ps1"));
    }
    if let Ok(res) = app.path().resource_dir() {
        candidates.push(res.join("Invoke-WorkerGuest.ps1"));
    }
    candidates.push(PathBuf::from(DEFAULT_ROOT).join("Invoke-WorkerGuest.ps1"));
    candidates.into_iter().find(|p| p.is_file())
}

fn local_computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows PC".into())
}

fn read_pairing_meta(dir: &Path) -> (Option<String>, Option<String>, String) {
    let mut manager_name: Option<String> = fs::read_to_string(dir.join("worker-meta.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v["manager"].as_str().map(str::to_owned))
        .filter(|s| !s.trim().is_empty());
    let mut manager_addr: Option<String> = None;
    let mut host_name = local_computer_name();
    if let Ok(raw) = fs::read_to_string(dir.join("worker-link.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        if let Some(addr) = v["address"].as_str().filter(|s| !s.is_empty()) {
            manager_addr = Some(addr.to_owned());
        }
        if let Some(name) = v["name"].as_str().filter(|s| !s.trim().is_empty()) {
            host_name = name.to_owned();
        }
    }
    if manager_name.is_none() {
        manager_name = manager_addr.clone();
    }
    (manager_name, manager_addr, host_name)
}

fn save_manager_name(dir: &Path, manager: &str) {
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(
        dir.join("worker-meta.json"),
        json!({"manager": manager}).to_string(),
    );
}

fn is_file_locked(path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).open(path) else {
        return false;
    };
    matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
}

/// Live build activity written by `gitterup.exe agent` into `assigned-activity.json`.
#[derive(Clone, Debug)]
struct WorkerActivity {
    project: String,
    title: String,
    stage: String,
    started_at: u64,
}

impl WorkerActivity {
    fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            project: v["project"].as_str()?.to_owned(),
            title: v["title"].as_str()?.to_owned(),
            stage: v["stage"].as_str()?.to_owned(),
            started_at: v["started_at"].as_u64()?,
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "project": self.project,
            "title": self.title,
            "stage": self.stage,
            "started_at": self.started_at,
        })
    }
}

fn read_activity(dir: &Path, assigned: bool) -> Option<WorkerActivity> {
    if !assigned {
        return None;
    }
    let raw = fs::read_to_string(dir.join("assigned-activity.json")).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    WorkerActivity::from_value(&value)
}

fn format_elapsed(started_at: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let secs = now.saturating_sub(started_at);
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

fn truncate_chars(text: String, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[derive(Clone, Debug)]
struct LiveStatus {
    paired: bool,
    running: bool,
    connected: bool,
    assigned: bool,
    base_ready: bool,
    manager: Option<String>,
    address: Option<String>,
    host_name: String,
    activity: Option<WorkerActivity>,
}

impl LiveStatus {
    fn tooltip(&self) -> String {
        if !self.paired {
            return if self.base_ready {
                "GitterUp — Ready to pair".into()
            } else {
                "GitterUp — Setup needed".into()
            };
        }
        if self.assigned
            && let Some(act) = &self.activity
        {
            let elapsed = format_elapsed(act.started_at);
            return truncate_chars(
                format!(
                    "GitterUp — {} {} · {} ({elapsed})",
                    act.stage, act.project, act.title
                ),
                120,
            );
        }
        let peer = self.manager.as_deref().unwrap_or("manager");
        let state = if self.assigned {
            "Working"
        } else if self.connected {
            "Connected (Idle)"
        } else if self.running {
            "Connecting…"
        } else {
            "Stopped"
        };
        truncate_chars(format!("GitterUp — Paired with {peer} · {state}"), 120)
    }

    fn menu_label(&self) -> String {
        if !self.paired {
            return if self.base_ready {
                "Not paired · Open GitterUp to join".into()
            } else {
                "Setup needed · Open GitterUp".into()
            };
        }
        if self.assigned
            && let Some(act) = &self.activity
        {
            let elapsed = format_elapsed(act.started_at);
            return truncate_chars(
                format!(
                    "{}: {} · {} ({elapsed})",
                    act.stage, act.project, act.title
                ),
                96,
            );
        }
        let peer = self.manager.as_deref().unwrap_or("manager");
        let state = if self.assigned {
            "Working"
        } else if self.connected {
            "Connected (Idle)"
        } else if self.running {
            "Connecting…"
        } else {
            "Stopped"
        };
        truncate_chars(format!("Paired with {peer} · {state}"), 96)
    }
}

#[derive(Default)]
pub(crate) struct WinState {
    enroll_child: Option<Child>,
    worker_child: Option<Child>,
    prepared: bool,
}

impl WinState {
    fn stop_enroll(&mut self) {
        if let Some(mut child) = self.enroll_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn own_worker_alive(&mut self) -> bool {
        if let Some(child) = self.worker_child.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                _ => {
                    self.worker_child = None;
                }
            }
        }
        false
    }

    fn status(&mut self, dir: &Path) -> LiveStatus {
        let paired = dir.join("worker-link.json").is_file();
        let assigned = dir.join("assigned-guest").is_file();
        let running = self.own_worker_alive() || is_file_locked(&dir.join("manager.lock"));
        let connected = running && is_file_locked(&dir.join("service.ready"));
        let base_ready = base_vhdx_path().is_file() && credential_path().is_file();
        let (manager, address, host_name) = read_pairing_meta(dir);
        let activity = read_activity(dir, assigned);
        LiveStatus {
            paired,
            running,
            connected,
            assigned,
            base_ready,
            manager,
            address,
            host_name,
            activity,
        }
    }

    fn start_worker(&mut self, app: &AppHandle, dir: &Path) -> Result<()> {
        ensure!(
            dir.join("worker-link.json").is_file(),
            "Pair this Windows PC with a manager first."
        );
        if self.own_worker_alive() || is_file_locked(&dir.join("manager.lock")) {
            return Ok(());
        }
        fs::create_dir_all(dir)?;
        let binary = worker_binary(app)?;
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("worker.log"))?;
        let log_err = log_file.try_clone()?;
        let mut cmd = hidden_cmd(&binary);
        cmd.args(["--data"])
            .arg(dir)
            .arg("agent")
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err));
        let child = cmd.spawn().context("Could not start gitterup.exe agent.")?;
        self.worker_child = Some(child);

        for _ in 0..25 {
            if is_file_locked(&dir.join("manager.lock")) {
                return Ok(());
            }
            if !self.own_worker_alive() {
                bail!("gitterup.exe agent exited immediately. Check worker.log in the GitterUp data folder.");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    fn stop_worker(&mut self, dir: &Path, allow_busy: bool) -> Result<()> {
        if !allow_busy {
            ensure!(
                !dir.join("assigned-guest").is_file(),
                "A build is currently running. Wait for cleanup to finish before stopping the worker."
            );
        }
        if let Some(mut child) = self.worker_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if is_file_locked(&dir.join("manager.lock")) {
            // Also stop an externally launched worker (for example the GitterUpWorker Scheduled Task).
            let _ = hidden_cmd("schtasks.exe")
                .args(["/End", "/TN", "GitterUpWorker"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Ok(marker) = fs::read_to_string(dir.join("service.ready"))
                && let Some(pid) = marker.trim().strip_prefix("worker ")
                && pid.chars().all(|c| c.is_ascii_digit())
            {
                let _ = hidden_cmd("taskkill.exe")
                    .args(["/PID", pid, "/T", "/F"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            for _ in 0..20 {
                if !is_file_locked(&dir.join("manager.lock")) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        Ok(())
    }
}

impl Drop for WinState {
    fn drop(&mut self) {
        self.stop_enroll();
        if let Some(mut child) = self.worker_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

type SharedWin = Arc<Mutex<WinState>>;

/// Inspect Windows host prerequisites (PowerShell 7, Hyper-V, Default Switch, base.vhdx,
/// DPAPI guest credential, cores, memory, free disk space) without mutating host state.
fn inspect_windows_host(app: &AppHandle, dir: &Path) -> Result<Value> {
    let binary = worker_binary(app)?;
    let out = hidden_cmd(&binary)
        .args(["--data"])
        .arg(dir)
        .arg("preflight")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    ensure!(
        out.status.success(),
        "Could not inspect this Windows PC. Confirm PowerShell 7 (pwsh) is installed and retry."
    );
    let mut report: Value = serde_json::from_slice(&out.stdout)?;

    let pwsh_ok = hidden_cmd("pwsh")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let default_switch_ok = pwsh_ok
        && hidden_cmd("pwsh")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "if (Get-VMSwitch -Name '{}' -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}",
                    switch_name().replace('\'', "''")
                ),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    let base_exists = base_vhdx_path().is_file();
    let cred_exists = credential_path().is_file();

    let mut ready_issue: Option<String> = None;
    if !pwsh_ok {
        ready_issue = Some(
            "Install PowerShell 7 (winget install --id Microsoft.PowerShell --exact) and click Check again."
                .into(),
        );
    } else if !report["virtualization"].as_bool().unwrap_or(false) {
        ready_issue = Some(
            "Enable Hyper-V (Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All), reboot, and click Check again."
                .into(),
        );
    } else if !default_switch_ok {
        ready_issue = Some(format!(
            "Hyper-V switch '{}' was not found. Enable the Hyper-V Default Switch and click Check again.",
            switch_name()
        ));
    } else if !base_exists || !cred_exists {
        ready_issue = Some(
            "Build the sealed Windows base image first: pwsh -File .\\windows\\Build-BaseImage.ps1 -IsoPath <Win11.iso>"
                .into(),
        );
    } else if let Some(script) = guest_script_path(app) {
        let ready = hidden_cmd("pwsh")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .args(["-Action", "Ready", "-BaseDisk"])
            .arg(base_vhdx_path())
            .arg("-WorkRoot")
            .arg(work_root_path())
            .arg("-CredentialPath")
            .arg(credential_path())
            .args(["-SwitchName", &switch_name()])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()?;
        if !ready.status.success() {
            let detail = String::from_utf8_lossy(&ready.stderr).trim().to_owned();
            ready_issue = Some(if detail.is_empty() {
                "Windows Hyper-V worker prerequisites are not ready. See windows/README.md.".into()
            } else {
                detail
            });
        }
    }

    report["pwsh"] = json!(pwsh_ok);
    report["defaultSwitch"] = json!(default_switch_ok);
    report["credentialReady"] = json!(cred_exists);
    report["template"] = json!(base_exists && cred_exists && ready_issue.is_none());
    if report["issue"].is_null()
        && let Some(issue) = ready_issue
    {
        report["issue"] = json!(issue);
    }
    Ok(report)
}

/// Show and focus the main GitterUp window, creating it if it does not exist yet.
fn open_or_focus_window(app: &AppHandle) -> Result<()> {
    if let Some(window) = app.get_webview_window("welcome") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    let dir = data_dir()?;
    let paired = dir.join("worker-link.json").is_file();
    let url = if paired {
        "index.html?welcome&worker"
    } else {
        "index.html?welcome"
    };
    let window = WebviewWindowBuilder::new(app, "welcome", WebviewUrl::App(url.into()))
        .title("GitterUp")
        .inner_size(940., 740.)
        .min_inner_size(420., 560.)
        .on_navigation(|target| {
            ((target.scheme() == "http" || target.scheme() == "https")
                && target.host_str() == Some("tauri.localhost"))
                || (target.scheme() == "tauri" && target.host_str() == Some("localhost"))
        })
        .build()?;
    let win_for_close = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            // Hide to the System Tray so the background worker keeps running.
            api.prevent_close();
            let _ = win_for_close.hide();
        }
    });
    Ok(())
}

/// Handle setup, pairing, and live worker management actions from the Svelte UI on Windows.
#[tauri::command]
pub(crate) async fn first_run(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SharedWin>,
    action: String,
    #[allow(unused_variables)] org: Option<String>,
    enrollment: Option<Value>,
    #[allow(unused_variables)] progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Value, String> {
    let shared = state.inner().clone();
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<Value> {
        let dir = data_dir()?;
        let mut guard = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen GitterUp and retry."))?;
        match action.as_str() {
            "inspect" => inspect_windows_host(&app, &dir),
            "prepare" => {
                let report = inspect_windows_host(&app, &dir)?;
                if let Some(issue) = report["issue"].as_str() {
                    bail!("{issue}");
                }
                guard.prepared = true;
                Ok(json!({
                    "registered": false,
                    "connected": false,
                    "running": false,
                    "worker": dir.join("worker-link.json").is_file()
                }))
            }
            "discover_managers" => {
                let binary = worker_binary(&app)?;
                let out = hidden_cmd(&binary)
                    .args(["--data"])
                    .arg(&dir)
                    .arg("discover")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()?;
                ensure!(
                    out.status.success(),
                    "Could not scan the local network for managers."
                );
                Ok(serde_json::from_slice(&out.stdout)?)
            }
            "enroll" => {
                ensure!(
                    guard.prepared || (base_vhdx_path().is_file() && credential_path().is_file()),
                    "Verify this Windows PC first."
                );
                guard.stop_enroll();
                fs::create_dir_all(&dir)?;
                let request = enrollment.context("Enter the pairing details.")?;
                let binary = worker_binary(&app)?;
                let mut child = hidden_cmd(&binary)
                    .args(["--data"])
                    .arg(&dir)
                    .arg("enroll")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                child
                    .stdin
                    .take()
                    .context("Could not start pairing")?
                    .write_all(&serde_json::to_vec(&request)?)?;
                guard.enroll_child = Some(child);
                Ok(Value::Null)
            }
            "pair_status" => {
                let child = guard.enroll_child.as_mut().context("Restart pairing.")?;
                if child.try_wait()?.is_none() {
                    return Ok(Value::Null);
                }
                let output = guard.enroll_child.take().unwrap().wait_with_output()?;
                if !output.status.success() {
                    let errors = String::from_utf8_lossy(&output.stderr);
                    let reason = errors
                        .lines()
                        .find_map(|line| line.strip_prefix("Error: "))
                        .unwrap_or("Check the code and try again.");
                    bail!("{reason}")
                }
                let reply: Value = serde_json::from_slice(&output.stdout)?;
                if let Some(manager) = reply["manager"].as_str() {
                    save_manager_name(&dir, manager);
                }
                Ok(reply)
            }
            "cancel_pair" => {
                guard.stop_enroll();
                Ok(Value::Null)
            }
            "worker_connection" => {
                let st = guard.status(&dir);
                Ok(json!({
                    "connected": st.connected,
                    "assigned": st.assigned,
                    "running": st.running,
                    "manager": st.manager,
                    "address": st.address,
                    "hostName": st.host_name,
                    "baseReady": st.base_ready,
                    "activity": st.activity.as_ref().map(WorkerActivity::to_value),
                }))
            }
            "worker_state" => Ok(Value::Bool(guard.status(&dir).running)),
            "start_worker" => {
                guard.start_worker(&app, &dir)?;
                Ok(Value::Null)
            }
            "stop_worker" => {
                guard.stop_worker(&dir, false)?;
                Ok(Value::Null)
            }
            "forget_worker" => {
                guard.stop_enroll();
                guard.stop_worker(&dir, false)?;
                let key = dir.join("worker-link.json");
                ensure!(key.is_file(), "This Windows PC has no saved pairing.");
                fs::remove_file(&key)?;
                let _ = fs::remove_file(dir.join("worker-meta.json"));
                Ok(Value::Null)
            }
            "reopen" => {
                ensure!(
                    dir.join("worker-link.json").is_file(),
                    "This Windows PC is not paired yet."
                );
                Ok(Value::Null)
            }
            _ => bail!("This action is not supported on Windows workers yet."),
        }
    })
    .await
    .map_err(|_| "Action interrupted. Reopen GitterUp and retry.".to_string())?
    .map_err(|e| e.to_string())
}

/// Launch the Windows Tauri 2 desktop application with a live System Tray icon
/// and hidden background worker supervision.
pub(crate) fn run() {
    let shared = SharedWin::default();
    let setup_state = shared.clone();

    tauri::Builder::default()
        .manage(shared)
        .invoke_handler(tauri::generate_handler![first_run])
        .setup(move |app| {
            let dir = data_dir()?;
            let initial = {
                let mut guard = setup_state.lock().unwrap();
                if dir.join("worker-link.json").is_file() {
                    let _ = guard.start_worker(app.handle(), &dir);
                }
                guard.status(&dir)
            };

            let status_item = MenuItem::with_id(
                app,
                "status",
                initial.menu_label(),
                false,
                None::<&str>,
            )?;
            let open_item = MenuItem::with_id(
                app,
                "open",
                "Open GitterUp",
                true,
                None::<&str>,
            )?;
            let toggle_label = if initial.running {
                "Stop Worker"
            } else {
                "Start Worker"
            };
            let toggle_item = MenuItem::with_id(
                app,
                "toggle",
                toggle_label,
                initial.paired && !initial.assigned,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

            let menu = MenuBuilder::new(app)
                .item(&status_item)
                .separator()
                .item(&open_item)
                .item(&toggle_item)
                .separator()
                .item(&quit_item)
                .build()?;

            let icon = Image::from_bytes(include_bytes!("../icons/icon.png"))?;
            let state_for_menu = setup_state.clone();
            let status_for_menu = status_item.clone();
            let toggle_for_menu = toggle_item.clone();

            let _tray = TrayIconBuilder::with_id(TRAY_ID)
                .icon(icon)
                .tooltip(initial.tooltip())
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = open_or_focus_window(tray.app_handle());
                    }
                })
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => {
                        let _ = open_or_focus_window(app);
                    }
                    "toggle" => {
                        let app_handle = app.clone();
                        let state = state_for_menu.clone();
                        let status_item = status_for_menu.clone();
                        let toggle_item = toggle_for_menu.clone();
                        std::thread::spawn(move || {
                            if let Ok(dir) = data_dir() {
                                let st = {
                                    let mut guard = state.lock().unwrap();
                                    let current = guard.status(&dir);
                                    if current.running {
                                        let _ = guard.stop_worker(&dir, false);
                                    } else if current.paired {
                                        let _ = guard.start_worker(&app_handle, &dir);
                                    }
                                    guard.status(&dir)
                                };
                                let _ = status_item.set_text(st.menu_label());
                                let _ = toggle_item.set_text(if st.running {
                                    "Stop Worker"
                                } else {
                                    "Start Worker"
                                });
                                let _ = toggle_item.set_enabled(st.paired && !st.assigned);
                                if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
                                    let _ = tray.set_tooltip(Some(st.tooltip()));
                                }
                            }
                        });
                    }
                    "quit" => {
                        if let Ok(dir) = data_dir() {
                            let mut guard = state_for_menu.lock().unwrap();
                            // Stop only our supervised worker on quit if idle.
                            if let Some(mut child) = guard.worker_child.take()
                                && !dir.join("assigned-guest").is_file()
                            {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            // Open the visual desktop window on launch so the operator immediately sees status/setup.
            open_or_focus_window(app.handle())?;

            // Periodically refresh the tray tooltip and menu status line.
            let app_for_poll = app.handle().clone();
            let state_for_poll = setup_state.clone();
            let status_for_poll = status_item.clone();
            let toggle_for_poll = toggle_item.clone();
            std::thread::spawn(move || {
                let mut last_tip = String::new();
                loop {
                    std::thread::sleep(Duration::from_secs(3));
                    let Ok(dir) = data_dir() else {
                        continue;
                    };
                    let st = {
                        let mut guard = state_for_poll.lock().unwrap();
                        guard.status(&dir)
                    };
                    let tip = st.tooltip();
                    if tip != last_tip {
                        if let Some(tray) = app_for_poll.tray_by_id(TRAY_ID) {
                            let _ = tray.set_tooltip(Some(&tip));
                        }
                        let _ = status_for_poll.set_text(st.menu_label());
                        let _ = toggle_for_poll.set_text(if st.running {
                            "Stop Worker"
                        } else {
                            "Start Worker"
                        });
                        let _ = toggle_for_poll.set_enabled(st.paired && !st.assigned);
                        last_tip = tip;
                    }
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Unable to open GitterUp");
}
