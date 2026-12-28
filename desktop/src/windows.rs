//! Native Windows desktop UI, System Tray icon, and hidden background worker supervision.
//! Uses `CREATE_NO_WINDOW` on all child processes so no console window ever flashes on the desktop.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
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
const WINDOWS_ISO_DOWNLOAD_URL: &str = "https://www.microsoft.com/software-download/windows11";
const ALLOWED_EXTERNAL_URLS: &[&str] = &[
    WINDOWS_ISO_DOWNLOAD_URL,
    "https://briskhavenlabs.com",
    "https://lovelyauth.com",
    "https://agendabell.com",
    "https://gitterup.com",
    "https://github.com/BriskhavenLabs/gitterup",
];
const EMBEDDED_BUILD_BASE_PS1: &str = include_str!("../../windows/Build-BaseImage.ps1");
const EMBEDDED_PREPARE_GUEST_PS1: &str = include_str!("../../windows/Prepare-Guest.ps1");
const EMBEDDED_INVOKE_GUEST_PS1: &str = include_str!("../../windows/Invoke-WorkerGuest.ps1");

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

/// Extract embedded Windows setup and worker helper scripts into `<data_dir>\scripts\`
/// so `GitterUp.exe` works standalone on a fresh PC without any repository checkout.
fn ensure_embedded_scripts(dir: &Path) -> Result<PathBuf> {
    let scripts_dir = dir.join("scripts");
    fs::create_dir_all(&scripts_dir)?;
    for (name, body) in [
        ("Build-BaseImage.ps1", EMBEDDED_BUILD_BASE_PS1),
        ("Prepare-Guest.ps1", EMBEDDED_PREPARE_GUEST_PS1),
        ("Invoke-WorkerGuest.ps1", EMBEDDED_INVOKE_GUEST_PS1),
    ] {
        let dest = scripts_dir.join(name);
        let needs_write = fs::read_to_string(&dest)
            .map(|existing| existing != body)
            .unwrap_or(true);
        if needs_write {
            fs::write(&dest, body)?;
        }
    }
    Ok(scripts_dir)
}

/// Locate PowerShell 7 (`pwsh.exe`), checking standard installation paths first so a
/// freshly installed PowerShell 7 is detected immediately without restarting GitterUp.
fn find_pwsh() -> Option<PathBuf> {
    for candidate in [
        PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
        PathBuf::from(r"C:\Program Files (x86)\PowerShell\7\pwsh.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("pwsh.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Scan `%USERPROFILE%\Downloads` for the newest Windows 11 ISO (`Win11*.iso` / `Windows11*.iso`)
/// so users who already downloaded the ISO get an automatic one-click selection.
fn detect_windows_iso() -> Option<String> {
    let downloads = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join("Downloads"))
        .or_else(dirs::download_dir)?;
    let entries = fs::read_dir(&downloads).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".iso") {
            continue;
        }
        if !(lower.contains("win11") || lower.contains("windows11") || lower.contains("windows_11"))
        {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(prev, _)| modified > *prev) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path.to_string_lossy().into_owned())
}

fn reboot_marker_path(dir: &Path) -> PathBuf {
    dir.join("hyperv-reboot-pending")
}

/// Inspect Windows host qualification and idempotent setup step flags using built-in
/// Windows PowerShell 5.1 so checks work cleanly even before PowerShell 7 or Hyper-V is installed.
fn inspect_windows_host(_app: &AppHandle, dir: &Path) -> Result<Value> {
    let base_disk = base_vhdx_path();
    let drive_letter = base_disk
        .to_string_lossy()
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .unwrap_or('C');
    let escaped_switch = switch_name().replace('\'', "''");
    let probe_script = format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
$os = Get-CimInstance Win32_OperatingSystem
$cs = Get-CimInstance Win32_ComputerSystem
$procs = @(Get-CimInstance Win32_Processor)
$ed = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').EditionID
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
$elevated = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$hvPresent = [bool]$cs.HypervisorPresent
$vtEnabled = @($procs | Where-Object {{ $_.VirtualizationFirmwareEnabled -eq $true }}).Count -gt 0
$freeGiB = [Math]::Floor(((Get-PSDrive -Name '{drive_letter}' -PSProvider FileSystem).Free) / 1GB)
$memGiB = [Math]::Floor($cs.TotalPhysicalMemory / 1GB)
$hvEnabled = $false
$rebootPending = $false
if ($elevated) {{
  try {{
    $feat = Get-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V-All -ErrorAction Stop
    if ($feat.State -eq 'Enabled') {{ $hvEnabled = $true }}
    elseif ($feat.State -eq 'EnablePending') {{ $rebootPending = $true }}
  }} catch {{}}
}}
if (!$hvEnabled -and !$rebootPending) {{
  if ((Get-Command Get-VM -ErrorAction SilentlyContinue) -and (Get-Service vmms -ErrorAction SilentlyContinue)) {{
    $hvEnabled = $true
  }}
}}
$switchOk = $false
if ($hvEnabled -and (Get-Command Get-VMSwitch -ErrorAction SilentlyContinue)) {{
  $switchOk = [bool](Get-VMSwitch -Name '{escaped_switch}' -ErrorAction SilentlyContinue)
}}
[pscustomobject]@{{
  caption = [string]$os.Caption
  edition_id = [string]$ed
  arch = [string]$env:PROCESSOR_ARCHITECTURE
  cores = [int][Environment]::ProcessorCount
  memory = [int]$memGiB
  free = [int]$freeGiB
  hypervisor_present = $hvPresent
  vt_enabled = $vtEnabled
  is_elevated = $elevated
  hyperv_enabled = $hvEnabled
  reboot_pending = $rebootPending
  default_switch = $switchOk
}} | ConvertTo-Json -Compress"#
    );

    let out = hidden_cmd("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &probe_script])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("Could not inspect this Windows PC.")?;
    ensure!(
        out.status.success(),
        "Could not inspect this Windows PC's hardware and Windows edition."
    );
    let probe: Value = serde_json::from_slice(&out.stdout)
        .context("Could not parse Windows host inspection output.")?;

    let caption = probe["caption"].as_str().unwrap_or("Windows").trim().to_owned();
    let edition_id = probe["edition_id"].as_str().unwrap_or("").trim().to_owned();
    let arch = probe["arch"].as_str().unwrap_or("").trim().to_ascii_uppercase();
    let cores = probe["cores"].as_u64().unwrap_or(0);
    let memory = probe["memory"].as_u64().unwrap_or(0);
    let free = probe["free"].as_u64().unwrap_or(0);
    let hypervisor_present = probe["hypervisor_present"].as_bool().unwrap_or(false);
    let vt_enabled = probe["vt_enabled"].as_bool().unwrap_or(false);
    let is_elevated = probe["is_elevated"].as_bool().unwrap_or(false);
    let hyperv_enabled = probe["hyperv_enabled"].as_bool().unwrap_or(false);
    let default_switch = probe["default_switch"].as_bool().unwrap_or(false);

    let reboot_marker = reboot_marker_path(dir);
    if hyperv_enabled && reboot_marker.is_file() {
        let _ = fs::remove_file(&reboot_marker);
    }
    let reboot_required =
        !hyperv_enabled && (probe["reboot_pending"].as_bool().unwrap_or(false) || reboot_marker.is_file());

    let pwsh_path = find_pwsh();
    let pwsh_installed = pwsh_path.is_some();

    let base_exists = base_disk.is_file();
    let cred_exists = credential_path().is_file();
    let mut base_ready = base_exists && cred_exists;
    if base_ready
        && hyperv_enabled
        && let Some(pwsh) = &pwsh_path
        && let Ok(scripts_dir) = ensure_embedded_scripts(dir)
    {
        let ready = hidden_cmd(pwsh)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(scripts_dir.join("Invoke-WorkerGuest.ps1"))
            .args(["-Action", "Ready", "-BaseDisk"])
            .arg(&base_disk)
            .arg("-WorkRoot")
            .arg(work_root_path())
            .arg("-CredentialPath")
            .arg(credential_path())
            .args(["-SwitchName", &switch_name()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ready {
            base_ready = false;
        }
    }

    // Hard qualification checks: warn clearly up-front before setup starts.
    let mut qualification_issues: Vec<String> = Vec::new();
    if arch != "AMD64" && arch != "X64" {
        qualification_issues.push(format!(
            "Windows builds require a 64-bit x64 Windows PC (detected {arch})."
        ));
    }
    let ed_lower = edition_id.to_ascii_lowercase();
    let cap_lower = caption.to_ascii_lowercase();
    let is_home = matches!(
        ed_lower.as_str(),
        "core" | "coresinglelanguage" | "coren" | "corecountryspecific"
    ) || (cap_lower.contains("home")
        && !cap_lower.contains("pro")
        && !cap_lower.contains("enterprise")
        && !cap_lower.contains("education"));
    if is_home {
        qualification_issues.push(
            "Windows Home does not include Hyper-V. Upgrade to Windows 10/11 Pro, Enterprise, or Education to run Windows builds."
                .into(),
        );
    }
    if !hypervisor_present && !vt_enabled {
        qualification_issues.push(
            "Hardware virtualization (Intel VT-x / AMD-V) is disabled in BIOS/UEFI. Enable virtualization in your PC firmware settings and restart."
                .into(),
        );
    }
    if cores < 4 {
        qualification_issues.push(format!(
            "Needs at least 4 processor cores ({cores} available)."
        ));
    }
    if memory < 8 {
        qualification_issues.push(format!(
            "Needs at least 8 GiB of memory ({memory} GiB available)."
        ));
    }
    let min_disk = if base_ready { 15 } else { 45 };
    if free < min_disk {
        qualification_issues.push(if base_ready {
            format!("Needs at least 15 GiB free disk space to run Windows builds ({free} GiB available).")
        } else {
            format!("Needs at least 45 GiB free disk space to set up the Windows build image ({free} GiB available).")
        });
    }

    let qualified = qualification_issues.is_empty();
    let detected_iso = if base_ready {
        None
    } else {
        detect_windows_iso()
    };

    Ok(json!({
        "system": "Windows x64",
        "edition": caption,
        "cores": cores,
        "memory": memory,
        "free": free,
        "virtualization": hyperv_enabled,
        "lima": false,
        "template": base_ready,
        "qualified": qualified,
        "qualification_issues": qualification_issues,
        "is_elevated": is_elevated,
        "hyperv_enabled": hyperv_enabled,
        "reboot_required": reboot_required,
        "pwsh_installed": pwsh_installed,
        "pwsh": pwsh_installed,
        "defaultSwitch": default_switch,
        "credentialReady": cred_exists,
        "base_ready": base_ready,
        "detected_iso": detected_iso,
        "issue": qualification_issues.first().cloned(),
    }))
}

/// Re-launch GitterUp.exe with UAC Administrator elevation so it can enable Hyper-V
/// and build the sealed Windows base VHDX without asking the user to open a terminal.
fn relaunch_elevated(app: &AppHandle) -> Result<Value> {
    let exe = std::env::current_exe().context("Could not locate GitterUp.exe")?;
    let escaped = exe.to_string_lossy().replace('\'', "''");
    let status = hidden_cmd("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Start-Process -FilePath '{escaped}' -Verb RunAs"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Could not request Administrator permission.")?;
    ensure!(
        status.success(),
        "Administrator approval was cancelled. Click Continue as Administrator to finish setup."
    );
    app.exit(0);
    Ok(json!({"relaunched": true}))
}

/// Open a native Windows file dialog filtered to `*.iso` files using hidden PowerShell STA.
fn pick_windows_iso() -> Result<Value> {
    let script = r#"Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.OpenFileDialog
$dlg.Title = 'Choose Windows 11 x64 ISO'
$dlg.Filter = 'Windows ISO files (*.iso)|*.iso'
$downloads = Join-Path $env:USERPROFILE 'Downloads'
if (Test-Path -LiteralPath $downloads) { $dlg.InitialDirectory = $downloads }
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
  [Console]::Out.Write($dlg.FileName)
}"#;
    let out = hidden_cmd("powershell.exe")
        .args(["-NoProfile", "-STA", "-Command", script])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .context("Could not open the Windows file picker.")?;
    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok(json!({"path": if chosen.is_empty() { Value::Null } else { json!(chosen) }}))
}

/// Idempotently set up Hyper-V, PowerShell 7, and the sealed Windows 11 base VHDX
/// entirely inside GitterUp.exe with live UI progress and zero terminal windows.
fn setup_windows(
    app: &AppHandle,
    dir: &Path,
    iso_path: Option<String>,
    mut notify: impl FnMut(&str),
) -> Result<Value> {
    let report = inspect_windows_host(app, dir)?;
    if !report["qualified"].as_bool().unwrap_or(false) {
        let msg = report["qualification_issues"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .unwrap_or("This Windows PC does not meet the requirements for Windows builds.");
        bail!("{msg}");
    }

    let paired = dir.join("worker-link.json").is_file();
    if report["base_ready"].as_bool().unwrap_or(false)
        && report["hyperv_enabled"].as_bool().unwrap_or(false)
        && report["pwsh_installed"].as_bool().unwrap_or(false)
        && !report["reboot_required"].as_bool().unwrap_or(false)
    {
        notify("win_done");
        return Ok(json!({"ready": true, "reboot_required": false, "worker": paired}));
    }

    if report["reboot_required"].as_bool().unwrap_or(false) {
        return Ok(json!({"ready": false, "reboot_required": true, "worker": paired}));
    }

    ensure!(
        report["is_elevated"].as_bool().unwrap_or(false),
        "Administrator permission is required to enable Hyper-V and build the Windows image. Click Continue as Administrator."
    );

    // Step 1: Enable Hyper-V if needed.
    if !report["hyperv_enabled"].as_bool().unwrap_or(false) {
        notify("win_hyperv");
        let dism = hidden_cmd("dism.exe")
            .args([
                "/Online",
                "/Enable-Feature",
                "/FeatureName:Microsoft-Hyper-V-All",
                "/All",
                "/NoRestart",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("Could not run Windows feature setup for Hyper-V.")?;
        let code = dism.status.code().unwrap_or(-1);
        if code == 3010 || code == 194 {
            let _ = fs::create_dir_all(dir);
            let _ = fs::write(reboot_marker_path(dir), b"pending");
            return Ok(json!({"ready": false, "reboot_required": true, "worker": paired}));
        }
        if code != 0 {
            let stdout_text = String::from_utf8_lossy(&dism.stdout);
            let stderr_text = String::from_utf8_lossy(&dism.stderr);
            let detail = stdout_text
                .lines()
                .chain(stderr_text.lines())
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Could not enable Hyper-V.")
                .trim()
                .to_owned();
            bail!("Could not enable Hyper-V (exit {code}): {detail}");
        }
        let after = inspect_windows_host(app, dir)?;
        if !after["hyperv_enabled"].as_bool().unwrap_or(false) {
            let _ = fs::create_dir_all(dir);
            let _ = fs::write(reboot_marker_path(dir), b"pending");
            return Ok(json!({"ready": false, "reboot_required": true, "worker": paired}));
        }
    }

    // Step 2: Install PowerShell 7 automatically if missing.
    let pwsh_exe = match find_pwsh() {
        Some(path) => path,
        None => {
            notify("win_pwsh");
            let winget = hidden_cmd("winget.exe")
                .args([
                    "install",
                    "--id",
                    "Microsoft.PowerShell",
                    "--exact",
                    "--silent",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .context("Could not run winget to install PowerShell 7.")?;
            ensure!(
                winget.status.success() || find_pwsh().is_some(),
                "Could not install PowerShell 7 automatically. Check your internet connection and retry."
            );
            find_pwsh().context(
                "PowerShell 7 finished installing but pwsh.exe was not found yet. Close and reopen GitterUp to continue.",
            )?
        }
    };

    // Step 3: Build the sealed base VHDX + DPAPI credential using the embedded scripts.
    let current = inspect_windows_host(app, dir)?;
    if !current["base_ready"].as_bool().unwrap_or(false) {
        let chosen_iso = iso_path
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| current["detected_iso"].as_str().map(str::to_owned))
            .context("Choose a Windows 11 x64 ISO file first.")?;
        ensure!(
            Path::new(&chosen_iso).is_file(),
            "The selected Windows 11 ISO file could not be found."
        );
        let scripts_dir = ensure_embedded_scripts(dir)?;
        notify("win_iso");
        let mut child = hidden_cmd(&pwsh_exe)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(scripts_dir.join("Build-BaseImage.ps1"))
            .arg("-IsoPath")
            .arg(&chosen_iso)
            .arg("-OutputPath")
            .arg(base_vhdx_path())
            .arg("-CredentialPath")
            .arg(credential_path())
            .args(["-SwitchName", &switch_name()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Could not start the Windows base image builder.")?;

        let stderr_pipe = child.stderr.take();
        let stderr_reader = std::thread::spawn(move || -> String {
            let mut text = String::new();
            if let Some(mut pipe) = stderr_pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });

        let mut last_stdout_err: Option<String> = None;
        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed == "Mounting Windows 11 ISO…" {
                    notify("win_iso");
                } else if trimmed.starts_with("Applying ") && trimmed.ends_with("image…") {
                    notify("win_apply");
                } else if trimmed == "Writing unattended configuration…" {
                    notify("win_unattend");
                } else if trimmed == "Booting temporary Windows VM…" {
                    notify("win_boot");
                } else if trimmed == "Installing Git and GitHub Actions runner…" {
                    notify("win_runner");
                } else if trimmed == "Sealing Windows base image…" {
                    notify("win_seal");
                } else if trimmed == "Windows base image ready." {
                    notify("win_done");
                } else if !trimmed.is_empty() {
                    last_stdout_err = Some(trimmed.to_owned());
                }
            }
        }

        let status = child.wait()?;
        let stderr_text = stderr_reader.join().unwrap_or_default();
        if !status.success() {
            let detail = stderr_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned)
                .or(last_stdout_err)
                .unwrap_or_else(|| {
                    "Could not finish building the Windows base image. Check disk space and retry."
                        .into()
                });
            bail!("{detail}");
        }

        let verify = hidden_cmd(&pwsh_exe)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(scripts_dir.join("Invoke-WorkerGuest.ps1"))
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
        if !verify.status.success() {
            let detail = String::from_utf8_lossy(&verify.stderr).trim().to_owned();
            bail!(
                "{}",
                if detail.is_empty() {
                    "The sealed Windows base image did not pass readiness verification."
                } else {
                    &detail
                }
            );
        }
    }

    notify("win_done");
    Ok(json!({"ready": true, "reboot_required": false, "worker": paired}))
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
    options: Option<Value>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Value, String> {
    let shared = state.inner().clone();
    let app = window.app_handle().clone();
    let progress = progress.map(|id| id.channel_on::<_, String>(window.as_ref().clone()));
    tauri::async_runtime::spawn_blocking(move || -> Result<Value> {
        let dir = data_dir()?;
        let mut guard = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen GitterUp and retry."))?;
        match action.as_str() {
            "inspect" => inspect_windows_host(&app, &dir),
            "relaunch_elevated" => relaunch_elevated(&app),
            "pick_windows_iso" => pick_windows_iso(),
            "open_url" => {
                let url = options
                    .as_ref()
                    .and_then(|v| v["url"].as_str())
                    .unwrap_or("")
                    .trim_end_matches('/');
                let allowed = ALLOWED_EXTERNAL_URLS
                    .iter()
                    .copied()
                    .find(|candidate| *candidate == url);
                let Some(safe_url) = allowed else {
                    bail!("Unsupported external link.");
                };
                let _ = hidden_cmd("cmd.exe")
                    .args(["/C", "start", "", safe_url])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                Ok(Value::Null)
            }
            "setup_windows" => {
                let iso_path = options
                    .as_ref()
                    .and_then(|v| v["isoPath"].as_str())
                    .map(str::to_owned);
                let result = setup_windows(&app, &dir, iso_path, |stage| {
                    if let Some(channel) = &progress {
                        let _ = channel.send(stage.to_owned());
                    }
                })?;
                if result["ready"].as_bool().unwrap_or(false) {
                    guard.prepared = true;
                }
                Ok(result)
            }
            "prepare" => {
                let report = inspect_windows_host(&app, &dir)?;
                if !report["qualified"].as_bool().unwrap_or(false) {
                    let msg = report["issue"]
                        .as_str()
                        .unwrap_or("This Windows PC does not meet the requirements for Windows builds.");
                    bail!("{msg}");
                }
                ensure!(
                    report["base_ready"].as_bool().unwrap_or(false)
                        && report["hyperv_enabled"].as_bool().unwrap_or(false)
                        && report["pwsh_installed"].as_bool().unwrap_or(false),
                    "Finish setting up this Windows PC before pairing."
                );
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
