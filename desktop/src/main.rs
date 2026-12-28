//! Open the existing dashboard, or guide the owner through a first installation.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod github_links;
#[cfg(target_os = "macos")]
mod login;
#[cfg(target_os = "macos")]
mod resume;
#[cfg(target_os = "macos")]
mod ubuntu;
#[cfg(target_os = "macos")]
mod update;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
use anyhow::{Context, Result, bail, ensure};
#[cfg(target_os = "macos")]
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
#[cfg(target_os = "macos")]
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

#[cfg(target_os = "macos")]
use macos_app::{LABEL, Role, WORKER, dashboard, manager, root, same_service, service};
#[cfg(all(target_os = "macos", test))]
use macos_app::install_binary;

#[cfg(target_os = "macos")]
mod macos_app {
    use super::*;

pub(crate) const LABEL: &str = "app.gitterup.manager";
pub(crate) const WORKER: &str = "app.gitterup.worker";
const PATH: &str = "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin";

pub(crate) fn root() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Cannot open Application Support")?
        .join("gitterup"))
}
fn local(address: &str, setup: bool) -> Result<tauri::Url> {
    let url = tauri::Url::parse(address.trim())?;
    let secret = if setup {
        url.path().trim_start_matches('/')
    } else {
        url.fragment().unwrap_or_default()
    };
    ensure!(
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port().is_some()
            && url.query().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && (if setup {
                url.fragment().is_none()
            } else {
                url.path() == "/"
            })
            && secret.len() == 32
            && secret.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid local address"
    );
    Ok(url)
}
pub(crate) fn dashboard(root: &Path) -> Result<tauri::Url> {
    let url = local(&fs::read_to_string(root.join("dashboard.url"))?, false)?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], url.port().unwrap()));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300))?;
    Ok(url)
}
// A restart rotates both the port and the private launcher link. Ignore
// incomplete writes, unchanged links and managers that are not listening yet.
fn replacement(dir: &Path, current: &tauri::Url) -> Option<tauri::Url> {
    let text = fs::read_to_string(dir.join("dashboard.url")).ok()?;
    if text.trim() == current.as_str() {
        return None;
    }
    let next = dashboard(dir).ok()?;
    (next != *current).then_some(next)
}

fn show(app: &tauri::AppHandle, mut url: tauri::Url) -> Result<()> {
    let dir = root()?;
    let allowed = Arc::new(Mutex::new(url.origin()));
    let origin = allowed.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.clone()))
        .title("GitterUp")
        .inner_size(1000., 770.)
        .min_inner_size(380., 560.)
        .on_navigation(move |target| {
            let local = origin
                .lock()
                .is_ok_and(|current| target.origin() == *current);
            github_links::navigate(local, target)
        })
        .build()?;
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let Some(window) = app.get_webview_window("main") else {
                break;
            };
            let Some(next) = replacement(&dir, &url) else {
                continue;
            };
            *allowed.lock().unwrap() = next.origin();
            if window.navigate(next.clone()).is_ok() {
                if next.origin() == url.origin() {
                    // A fragment-only navigation does not reload the dashboard.
                    let _ = window.reload();
                }
                url = next;
            } else {
                *allowed.lock().unwrap() = url.origin();
            }
        }
    });
    Ok(())
}
pub(crate) fn manager(file: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(file);
    cmd.env("PATH", PATH)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GITTERUP_PROJECT")
        .env_remove("GITTERUP_GH_USER")
        .env_remove("GITTERUP_IMAGE")
        .arg("--data")
        .arg(dir)
        .stdin(Stdio::null());
    cmd
}
// Stream only known setup steps. Lima can also write arbitrary diagnostics
// to this pipe. Keep those out of the webview and drain it through cleanup.
fn prepare_mac(cmd: &mut Command, mut notify: impl FnMut(&str)) -> Result<()> {
    let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let mut reason = None;
    let output = BufReader::new(child.stderr.take().context("Missing setup output")?);
    let read = output
        .split(b'\n')
        .try_for_each(|line| -> std::io::Result<()> {
            let line = line?;
            let text = String::from_utf8_lossy(&line);
            match text.trim_end() {
                "Downloading and verifying Lima…" => notify("lima"),
                "Preparing Ubuntu for private checks…" => notify("ubuntu"),
                "Installing build tools…" => notify("tools"),
                "Starting a temporary computer…" => notify("verify"),
                "Running the sample build…" => notify("sample"),
                "Removing the temporary computer…" => notify("cleanup"),
                "Downloading Tart…" => notify("tart"),
                "Downloading macOS base image…" => notify("macos_download"),
                "Booting temporary macOS computer…" => notify("macos_boot"),
                "Installing GitHub Actions runner…" => notify("macos_runner"),
                "Sealing macOS base image…" => notify("macos_seal"),
                "macOS build computer is ready." | "macOS build computer is already ready." => {
                    notify("macos_done")
                }
                other if reason.is_none() => {
                    reason = other.strip_prefix("Error: ").map(str::to_owned)
                }
                _ => {}
            }
            Ok(())
        });
    let status = child.wait()?;
    read?;
    if !status.success() {
        bail!(
            "{}",
            reason
                .as_deref()
                .unwrap_or("Check disk space and your connection, then retry.")
        );
    }
    Ok(())
}

pub(crate) fn install_binary(source: &Path, dir: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let folder = dir.join("bin");
    fs::create_dir_all(&folder)?;
    let path = folder.join("gitterup");
    let bytes = fs::read(source)?;
    if path.exists() {
        ensure!(
            fs::read(&path)? == bytes,
            "Another GitterUp version is installed. It was left unchanged."
        );
    } else {
        let mut f = fs::OpenOptions::new()
            .mode(0o700)
            .write(true)
            .create_new(true)
            .open(&path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    Ok(path)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Worker,
    Manager,
    ManagerOnly,
}

pub(crate) fn service(dir: &Path, role: Role) -> Result<Vec<u8>> {
    let file = dir.join("bin/gitterup");
    let (label, arguments, log) = match role {
        Role::Worker => (WORKER, json!([file, "--data", dir, "agent"]), "worker.log"),
        Role::Manager | Role::ManagerOnly => {
            let mut args = vec![
                json!(file),
                json!("--data"),
                json!(dir),
                json!("serve"),
                json!("--desktop"),
                json!("--port"),
                json!("0"),
            ];
            if role == Role::ManagerOnly {
                args.push(json!("--manager-only"));
            }
            (LABEL, Value::Array(args), "manager.log")
        }
    };
    let config = json!({
        "Label":label,"ProgramArguments":arguments,
        "EnvironmentVariables":{"PATH":PATH},"RunAtLoad":true,"KeepAlive":true,
        "ThrottleInterval":15,"StandardErrorPath":dir.join(log)
    });
    let mut bytes = Vec::new();
    plist::to_writer_xml(&mut bytes, &config)?;
    Ok(bytes)
}
fn start(dir: &Path, role: Role) -> Result<tauri::Url> {
    if let Ok(url) = dashboard(dir) {
        return Ok(url);
    }
    ensure!(
        dir.join("project.json").is_file(),
        "Connect a project first."
    );
    register(dir, role)?;
    for _ in 0..100 {
        if let Ok(url) = dashboard(dir) {
            return Ok(url);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    bail!("The manager hasn’t started yet. Check Login Items in System Settings and retry.")
}

pub(crate) fn same_service(path: &Path, expected: &[u8]) -> Result<bool> {
    let saved: Value = plist::from_file(path)?;
    let required: Value = plist::from_bytes(expected)?;
    Ok(saved == required)
}
fn worker_running(dir: &Path) -> Result<bool> {
    let path = dirs::home_dir()
        .context("Home folder unavailable")?
        .join("Library/LaunchAgents")
        .join(format!("{WORKER}.plist"));
    if !path.try_exists()? || !same_service(&path, &service(dir, Role::Worker)?)? {
        return Ok(false);
    }
    let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output()?.stdout)?;
    let target = format!("gui/{}/{WORKER}", uid.trim());
    let result = Command::new("/bin/launchctl")
        .args(["print", &target])
        .output()?;
    Ok(result.status.success()
        && String::from_utf8_lossy(&result.stdout)
            .lines()
            .any(|line| line.trim() == "state = running"))
}
// Only a worker that answered a manager heartbeat holds the exclusive lock.
// Check the login service PID too, so an old marker cannot imply a connection.
fn worker_connection(dir: &Path, target: &str) -> Result<Value> {
    let assigned = dir.join("assigned-guest").try_exists()?;
    let running = update::ready(dir, true, target);
    let connected = if let Some(pid) = running {
        use std::io::Read;
        let mut file = fs::File::open(dir.join("service.ready"))?;
        let mut marker = String::new();
        file.read_to_string(&mut marker)?;
        marker == format!("worker {pid}")
            && matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
    } else {
        false
    };
    let activity: Option<Value> = if assigned {
        fs::read_to_string(dir.join("assigned-activity.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(|v| {
                v["project"].is_string()
                    && v["title"].is_string()
                    && v["stage"].is_string()
                    && v["started_at"].is_u64()
            })
    } else {
        None
    };
    Ok(json!({"connected":connected,"assigned":assigned,"running":running.is_some(),"activity":activity}))
}

fn forget_worker(dir: &Path) -> Result<()> {
    let folder = dirs::home_dir()
        .context("Home folder unavailable")?
        .join("Library/LaunchAgents");
    let path = folder.join(format!("{WORKER}.plist"));
    let key = dir.join("worker-link.json");
    ensure!(key.is_file(), "The worker has no saved pairing.");
    let installed = path.try_exists()?;
    if installed {
        ensure!(
            same_service(&path, &service(dir, Role::Worker)?)?,
            "Another worker owns this login service. It was left unchanged."
        );
    }
    let marker = dir.join("disconnecting");
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&marker)?;
    let result = (|| -> Result<()> {
        ensure!(
            !dir.join("assigned-guest").try_exists()?,
            "Let the current check finish before disconnecting."
        );
        if installed {
            let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output()?.stdout)?;
            let target = format!("gui/{}/{WORKER}", uid.trim());
            if Command::new("/bin/launchctl")
                .args(["print", &target])
                .output()?
                .status
                .success()
            {
                ensure!(
                    Command::new("/bin/launchctl")
                        .args(["bootout", &target])
                        .status()?
                        .success(),
                    "Could not stop this worker."
                );
            }
            fs::remove_file(&path)?;
        }
        fs::remove_file(&key)?;
        Ok(())
    })();
    fs::remove_file(marker)?;
    result
}

fn register(dir: &Path, role: Role) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let label = if role == Role::Worker { WORKER } else { LABEL };
    let folder = dirs::home_dir()
        .context("Home folder unavailable")?
        .join("Library/LaunchAgents");
    fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{label}.plist"));
    let bytes = service(dir, role)?;
    if path.exists() {
        ensure!(
            same_service(&path, &bytes)?,
            "An existing login service needs attention. It was left unchanged."
        );
    } else {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output()?.stdout)?;
    let domain = format!("gui/{}", uid.trim());
    let target = format!("{domain}/{label}");
    let mut launch = Command::new("/bin/launchctl");
    if Command::new("/bin/launchctl")
        .args(["print", &target])
        .output()?
        .status
        .success()
    {
        launch.args(["kickstart", &target]);
    } else {
        launch.args(["bootstrap", &domain]).arg(path);
    }
    ensure!(
        launch.status()?.success(),
        "Allow GitterUp in System Settings under Login Items, then retry."
    );
    Ok(())
}

#[derive(Default)]
struct Setup {
    child: Option<Child>,
    manager_role: Option<Role>,
}
impl Setup {
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    fn action(
        &mut self,
        action: &str,
        org: Option<String>,
        enrollment: Option<Value>,
        dir: &Path,
        source: &Path,
        notify: impl FnMut(&str),
    ) -> Result<Value> {
        match action {
            "discover_managers" => {
                let result = manager(source, dir).arg("discover").output()?;
                ensure!(
                    result.status.success(),
                    "Could not scan the local network for managers."
                );
                Ok(serde_json::from_slice(&result.stdout)?)
            }
            "list_gh_orgs" => {
                let result = manager(source, dir).arg("gh-orgs").output()?;
                if !result.status.success() {
                    return Ok(json!({"orgs": []}));
                }
                Ok(serde_json::from_slice(&result.stdout).unwrap_or_else(|_| json!({"orgs": []})))
            }
            "enroll" => {
                ensure!(
                    self.manager_role == Some(Role::Manager),
                    "Verify this Mac first."
                );
                ensure!(
                    !dir.join("app.json").exists()
                        && !dir.join("project.json").exists()
                        && !dir.join("manager-link.json").exists()
                        && !dir.join("paired-workers").exists(),
                    "This Mac is already a manager."
                );
                self.stop();
                let request = enrollment.context("Enter the pairing details.")?;
                let binary = install_binary(source, dir)?;
                let mut child = manager(&binary, dir)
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
                self.child = Some(child);
                Ok(Value::Null)
            }
            "pair_status" => {
                let child = self.child.as_mut().context("Restart pairing.")?;
                if child.try_wait()?.is_none() {
                    return Ok(Value::Null);
                }
                let output = self.child.take().unwrap().wait_with_output()?;
                if !output.status.success() {
                    let errors = String::from_utf8_lossy(&output.stderr);
                    let reason = errors
                        .lines()
                        .find_map(|line| line.strip_prefix("Error: "))
                        .unwrap_or("Check the code and try again.");
                    bail!("{reason}")
                }
                Ok(serde_json::from_slice(&output.stdout)?)
            }
            "cancel_pair" => {
                self.stop();
                Ok(Value::Null)
            }
            "forget_worker" => {
                self.stop();
                forget_worker(dir)?;
                Ok(Value::Null)
            }
            "worker_connection" => {
                let mut status = worker_connection(dir, &update::target(true)?)?;
                if let Ok(out) = manager(source, dir).arg("preflight").output()
                    && out.status.success()
                    && let Ok(preflight) = serde_json::from_slice::<Value>(&out.stdout)
                {
                    status["macosQualified"] = preflight["macos_qualified"].clone();
                    status["macosReady"] = preflight["macos_ready"].clone();
                    status["macosReason"] = preflight["macos_reason"].clone();
                }
                Ok(status)
            }
            "worker_state" => Ok(Value::Bool(worker_running(dir)?)),
            "start_worker" => {
                ensure!(
                    dir.join("worker-link.json").is_file(),
                    "Connect this Mac first."
                );
                ensure!(
                    dir.join("bin/gitterup").is_file(),
                    "The worker needs to be reinstalled."
                );
                register(dir, Role::Worker)?;
                for _ in 0..30 {
                    if worker_running(dir)? {
                        return Ok(Value::Null);
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
                bail!(
                    "The worker did not start. Check Login Items in System Settings and try again."
                )
            }
            "inspect" => {
                let result = manager(source, dir).arg("preflight").output()?;
                ensure!(
                    result.status.success(),
                    "Cannot inspect this Mac. Check that Lima can start and retry."
                );
                Ok(serde_json::from_slice(&result.stdout)?)
            }
            "resume_connect" | "manage_only" => {
                let role = if action == "resume_connect" {
                    resume::check(dir, source)?
                } else {
                    Role::ManagerOnly
                };
                if role == Role::ManagerOnly {
                    ensure!(
                        !dir.join("worker-link.json").try_exists()?,
                        "Disconnect this worker first."
                    );
                    ensure!(
                        !dir.join("setup-guest").try_exists()?,
                        "Finish cleaning up the previous setup first."
                    );
                    let plist = dirs::home_dir()
                        .context("Home folder unavailable")?
                        .join("Library/LaunchAgents")
                        .join(format!("{LABEL}.plist"));
                    ensure!(
                        !plist.try_exists()?
                            || same_service(&plist, &service(dir, Role::ManagerOnly)?)?,
                        "This Mac already has a different login service. Reconnect to your existing manager."
                    );
                }
                self.manager_role = Some(role);
                let mut result = resume::progress(dir, false);
                result["managerOnly"] = json!(role == Role::ManagerOnly);
                Ok(result)
            }
            "cleanup_setup" => {
                let result = manager(source, dir)
                    .args(["preflight", "--cleanup"])
                    .output()?;
                ensure!(
                    result.status.success(),
                    "Could not verify cleanup. Check that Lima is installed and no other setup is running, then retry."
                );
                Ok(Value::Null)
            }
            "prepare" | "repair_image" => {
                self.manager_role = None;
                let args = if action == "repair_image" {
                    ensure!(
                        !dir.join("setup-guest").try_exists()?,
                        "Finish the previous setup cleanup first."
                    );
                    ["image", "update"]
                } else {
                    ["preflight", "--prepare"]
                };
                prepare_mac(manager(source, dir).args(args), notify)?;
                self.manager_role = Some(Role::Manager);
                let mut result = resume::progress(dir, false);
                result["worker"] = json!(dir.join("worker-link.json").is_file());
                Ok(result)
            }
            "prepare_macos" => {
                prepare_mac(manager(source, dir).arg("prepare-macos"), notify)?;
                Ok(json!({"macosReady": true}))
            }
            "cancel_connect" => {
                self.stop();
                Ok(resume::progress(dir, false))
            }
            "connect" | "connect_link" => {
                let role = self
                    .manager_role
                    .context("Choose how to use this Mac first.")?;
                self.stop();
                let binary = install_binary(source, dir)?;
                let mut cmd = manager(&binary, dir);
                cmd.args(["connect", "--desktop"]);
                if let Some(name) = org {
                    ensure!(
                        !name.is_empty()
                            && name.len() <= 39
                            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                        "Enter the organization name only."
                    );
                    let check = manager(&binary, dir)
                        .args(["check-org", &name])
                        .output()?;
                    if !check.status.success() {
                        let stderr = String::from_utf8_lossy(&check.stderr);
                        let reason = stderr
                            .lines()
                            .find_map(|line| line.strip_prefix("Error: "))
                            .unwrap_or("GitHub organization was not found. Check the spelling and try again.");
                        bail!("{reason}")
                    }
                    cmd.args(["--org", &name]);
                }
                resume::remember(dir, role)?;
                let mut child = cmd.stdout(Stdio::piped()).spawn()?;
                let mut line = String::new();
                let mut reader = BufReader::new(
                    child
                        .stdout
                        .take()
                        .context("Couldn’t start the connection")?,
                );
                self.child = Some(child);
                reader.read_line(&mut line)?;
                let url = local(&line, true)
                    .context("Couldn’t start setup. Close other setup windows and retry.")?;
                if action == "connect_link" {
                    return Ok(json!({"url":url.as_str()}));
                }
                // The owner clicked the button naming the browser handoff.
                ensure!(
                    Command::new("/usr/bin/open")
                        .arg(url.as_str())
                        .status()?
                        .success(),
                    "Open your default browser and retry."
                );
                Ok(Value::Null)
            }
            "connected" => {
                let running = if let Some(child) = self.child.as_mut() {
                    child.try_wait()?.is_none()
                } else {
                    false
                };
                Ok(resume::progress(dir, running))
            }
            _ => bail!("Unknown setup step"),
        }
    }
}
impl Drop for Setup {
    fn drop(&mut self) {
        self.stop()
    }
}
type Shared = Arc<Mutex<Setup>>;

#[tauri::command]
async fn first_run(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Shared>,
    action: String,
    org: Option<String>,
    enrollment: Option<Value>,
    options: Option<Value>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Value, String> {
    if window.label() != "welcome" {
        return Err("Open the setup window first".into());
    }
    if action == "open_url" {
        let raw = options
            .as_ref()
            .and_then(|v| v["url"].as_str())
            .unwrap_or("");
        let parsed = tauri::Url::parse(raw).map_err(|_| "Unsupported external link.".to_string())?;
        if !github_links::approved(&parsed) {
            return Err("Unsupported external link.".into());
        }
        github_links::navigate(false, &parsed);
        return Ok(Value::Null);
    }
    let setup = state.inner().clone();
    let progress = progress.map(|id| id.channel_on::<_, String>(window.as_ref().clone()));
    tauri::async_runtime::spawn_blocking(move || -> Result<Value> {
        let dir = root()?;
        let source = window.app_handle().path().resource_dir()?.join("gitterup");
        let mut guard = setup
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen setup and retry."))?;
        if action == "update" {
            return Ok(json!({"worker":update::apply(&dir,&source)?}));
        }
        if action == "start" || action == "reopen" {
            let url = if action == "start" {
                let role = guard
                    .manager_role
                    .context("Choose how to use this Mac first.")?;
                install_binary(&source, &dir)?;
                let address = start(&dir, role)?;
                let _ = resume::finish(&dir);
                address
            } else {
                dashboard(&dir).context("The manager is still unavailable.")?
            };
            show(window.app_handle(), url)?;
            window.close()?;
            return Ok(Value::Null);
        }
        guard.action(&action, org, enrollment, &dir, &source, |stage| {
            if let Some(channel) = &progress {
                // Finish cleanup even if the window has closed.
                let _ = channel.send(stage.to_owned());
            }
        })
    })
    .await
    .map_err(|_| "Setup stopped. Reopen the app and retry.".to_string())?
    .map_err(|e| e.to_string())
}

pub(super) fn run() {
    tauri::Builder::default()
        .manage(Shared::default())
        .invoke_handler(tauri::generate_handler![first_run, login::manage_login])
        .setup(|app| {
            let dir = root()?;
            login::menu(app.handle())?;
            if login::stopped(&dir)? {
                login::window(app.handle())?;
                return Ok(());
            }
            let bundle = app.path().resource_dir()?.join("gitterup");
            let update = update::pending(&dir, &bundle).ok().flatten();
            if let Ok(url) = dashboard(&dir)
                && update.is_none()
            {
                show(app.handle(), url)?;
            } else {
                WebviewWindowBuilder::new(
                    app,
                    "welcome",
                    WebviewUrl::App(if let Some(worker) = update {
                        if worker {
                            "index.html?welcome&worker&update".into()
                        } else {
                            "index.html?welcome&update".into()
                        }
                    } else if dir.join("worker-link.json").is_file() {
                        "index.html?welcome&worker".into()
                    } else if resume::pending(&dir).is_some() {
                        "index.html?welcome&resume".into()
                    } else {
                        "index.html?welcome".into()
                    }),
                )
                .title(if update.is_some() {
                    "Update GitterUp"
                } else {
                    "Set up GitterUp"
                })
                .inner_size(940., 740.)
                .min_inner_size(380., 560.)
                .on_navigation(|target| {
                    let local = target.scheme() == "tauri" && target.host_str() == Some("localhost");
                    github_links::navigate(local, target)
                })
                .build()?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Unable to open GitterUp");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Runs a temporary setup server using a built manager"]
    fn private_setup_stays_local_and_can_be_cancelled() {
        use std::io::Read;
        fn read_page(url: &tauri::Url) -> (u16, String) {
            let port = url.port().unwrap();
            let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                socket,
                "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n",
                url.path()
            )
            .unwrap();
            let mut body = String::new();
            socket.read_to_string(&mut body).unwrap();
            assert!(body.starts_with("HTTP/1.1 200"));
            (port, body)
        }
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/gitterup");
        let dir = std::env::temp_dir().join(format!("gu-profile-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut setup = Setup {
            manager_role: Some(Role::ManagerOnly),
            child: None,
        };
        for org in [None, Some("example".to_string())] {
            let result = setup
                .action("connect_link", org.clone(), None, &dir, &source, |_| {})
                .unwrap();
            let url = local(result["url"].as_str().unwrap(), true).unwrap();
            let (port, body) = read_page(&url);
            assert_eq!(
                body.contains("organizations/example/settings/apps/new"),
                org.is_some()
            );
            setup
                .action("cancel_connect", None, None, &dir, &source, |_| {})
                .unwrap();
            assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
            assert!(!dir.join("app.json").exists() && !dir.join("project.json").exists());
        }
        // Simulate GitHub having returned a registration before the user
        // closed the original link. No key or GitHub access is needed here.
        let previous = setup
            .action(
                "connect_link",
                Some("example".into()),
                None,
                &dir,
                &source,
                |_| {},
            )
            .unwrap();
        fs::write(
            dir.join("app.json"),
            br#"{"id":42,"owner":{"login":"example"},"slug":"example-check"}"#,
        )
        .unwrap();
        let progress = setup
            .action("cancel_connect", None, None, &dir, &source, |_| {})
            .unwrap();
        assert_eq!(progress["owner"], "example");
        assert_eq!(progress["connected"], false);
        let role = resume::check(&dir, &source).unwrap();
        assert!(role == Role::ManagerOnly);
        let mut reopened = Setup {
            manager_role: Some(role),
            child: None,
        };
        let next = reopened
            .action("connect_link", None, None, &dir, &source, |_| {})
            .unwrap();
        assert_ne!(previous["url"], next["url"]);
        let url = local(next["url"].as_str().unwrap(), true).unwrap();
        let (_, body) = read_page(&url);
        assert!(
            body.contains("Find my projects")
                && body.contains("/apps/example-check/installations/new")
        );
        assert!(!body.contains("settings/apps/new"));
        reopened.stop();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_expected_local_links() {
        let key = "a".repeat(32);
        assert!(local(&format!("http://127.0.0.1:8765/#{key}"), false).is_ok());
        assert!(local(&format!("http://127.0.0.1:8765/{key}"), true).is_ok());
        assert!(local(&format!("http://127.0.0.1:8765/{key}"), false).is_err());
        assert!(local(&format!("http://example.org:8765/#{key}"), false).is_err());
        assert!(local("http://127.0.0.1:8765/#short", false).is_err());
    }
    #[test]
    fn reconnect_only_to_a_changed_listening_dashboard() {
        let dir = std::env::temp_dir().join(format!("gu-reconnect-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("dashboard.url");
        let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = socket.local_addr().unwrap();
        let first = local(&format!("http://{addr}/#{}", "a".repeat(32)), false).unwrap();
        assert!(replacement(&dir, &first).is_none());
        fs::write(&path, first.as_str()).unwrap();
        assert!(replacement(&dir, &first).is_none());
        fs::write(&path, "https://example.org/").unwrap();
        assert!(replacement(&dir, &first).is_none());
        let new = format!("http://{addr}/#{}", "b".repeat(32));
        fs::write(&path, &new).unwrap();
        assert_eq!(replacement(&dir, &first).unwrap().as_str(), new);
        // Drain the successful probe before dropping the listener. A parallel
        // child launch can briefly keep a descriptor alive on macOS.
        drop(socket.accept().unwrap());
        drop(socket);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while replacement(&dir, &first).is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "The stopped dashboard is still reachable"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn launch_agent_uses_separate_arguments() {
        let dir = Path::new("/Example/Folder with spaces");
        let bytes = service(dir, Role::Manager).unwrap();
        let config: Value = plist::from_bytes(&bytes).unwrap();
        assert_eq!(config["ProgramArguments"][2], dir.to_str().unwrap());
        assert_eq!(config["ProgramArguments"][3], "serve");
        assert_eq!(config["RunAtLoad"], true);
        assert_eq!(config["EnvironmentVariables"], json!({"PATH":PATH}));
    }
    #[test]
    fn image_repair_requires_cleanup_and_a_successful_test() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("gu-repair-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let source = dir.join("stub");
        fs::write(
            &source,
            r#"#!/bin/sh
set -eu
test "$1" = --data
test "$3" = image
test "$4" = update
test ! -e "$2/setup-guest"
test -f "$2/ready" || exit 1
"#,
        )?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700))?;
        let mut setup = Setup::default();
        fs::write(dir.join("setup-guest"), "pending")?;
        let result = setup.action("repair_image", None, None, &dir, &source, |_| {});
        assert!(result.unwrap_err().to_string().contains("cleanup"));
        fs::remove_file(dir.join("setup-guest"))?;
        assert!(
            setup
                .action("repair_image", None, None, &dir, &source, |_| {})
                .is_err()
        );
        assert!(setup.manager_role.is_none());
        fs::write(dir.join("ready"), "")?;
        let result = setup.action("repair_image", None, None, &dir, &source, |_| {})?;
        assert_eq!(result["connected"], false);
        assert!(setup.manager_role == Some(Role::Manager));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn setup_progress_filters_diagnostics_and_waits_for_exit() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            r#"exec >&2
echo "Downloading and verifying Lima…"
echo "Preparing Ubuntu for private checks…"
echo "private details: Installing build tools…"
echo "Installing build tools…"
echo "Starting a temporary computer…"
echo "Running the sample build…"
echo "Removing the temporary computer…"
echo "Error: Cleanup failed"
exit 1"#,
        ]);
        let mut steps = Vec::new();
        let result = prepare_mac(&mut cmd, |stage| steps.push(stage.to_owned()));
        assert_eq!(
            steps,
            ["lima", "ubuntu", "tools", "verify", "sample", "cleanup"]
        );
        assert_eq!(result.unwrap_err().to_string(), "Cleanup failed");
    }

    #[test]
    fn manager_only_cannot_enroll_as_a_worker() {
        let mut setup = Setup {
            manager_role: Some(Role::ManagerOnly),
            child: None,
        };
        let dir = Path::new("/Example");
        let result = setup.action("enroll", None, None, dir, dir, |_| {});
        assert_eq!(result.unwrap_err().to_string(), "Verify this Mac first.");
        let cfg: Value = plist::from_bytes(&service(dir, Role::ManagerOnly).unwrap()).unwrap();
        assert_eq!(
            cfg["ProgramArguments"],
            json!([
                "/Example/bin/gitterup",
                "--data",
                "/Example",
                "serve",
                "--desktop",
                "--port",
                "0",
                "--manager-only"
            ])
        );
    }

    #[test]
    fn worker_service_has_no_manager_or_github_arguments() {
        let bytes = service(Path::new("/Example"), Role::Worker).unwrap();
        let cfg: Value = plist::from_bytes(&bytes).unwrap();
        assert_eq!(cfg["Label"], WORKER);
        assert_eq!(
            cfg["ProgramArguments"],
            json!(["/Example/bin/gitterup", "--data", "/Example", "agent"])
        );
        assert_eq!(cfg["EnvironmentVariables"], json!({"PATH":PATH}));
    }
    #[test]
    fn existing_binaries_are_preserved() {
        let dir = std::env::temp_dir().join(format!("gu-binary-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("source");
        fs::write(&file, b"first").unwrap();
        let destination = install_binary(&file, &dir).unwrap();
        assert_eq!(install_binary(&file, &dir).unwrap(), destination);
        fs::write(&file, b"second").unwrap();
        assert!(install_binary(&file, &dir).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"first");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod service_test {
    use super::*;

    struct TestAgent {
        target: String,
    }
    impl Drop for TestAgent {
        fn drop(&mut self) {
            let _ = Command::new("/bin/launchctl")
                .args(["bootout", &self.target])
                .output();
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Starts a temporary service in the current graphical login"]
    fn isolated_login_service() {
        for role in [Role::Manager, Role::ManagerOnly] {
            check_login(role);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Starts a temporary worker service in the current graphical login"]
    fn isolated_worker_connection() -> Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        let root = std::env::temp_dir().join(format!("gu-worker-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = root.join("worker");
        let host = root.join("manager");
        fs::create_dir(&dir)?;
        let binary = install_binary(Path::new("../target/release/gitterup"), &dir)?;
        let address = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?;
        let invite = manager(&binary, &host)
            .args([
                "invite",
                "--listen",
                &address.to_string(),
                "--name",
                "Trial",
            ])
            .output()?;
        ensure!(
            invite.status.success(),
            "Unable to invite the temporary worker"
        );
        let mut join = manager(&binary, &dir)
            .arg("join")
            .stdin(Stdio::piped())
            .spawn()?;
        join.stdin.take().unwrap().write_all(&invite.stdout)?;
        ensure!(
            join.wait()?.success(),
            "Could not save the temporary pairing"
        );
        let mut settings: Value = plist::from_bytes(&service(&dir, Role::Worker)?)?;
        let label = format!("app.gitterup.test.worker.{}", std::process::id());
        settings["Label"] = json!(label);
        let file = root.join("worker.plist");
        plist::to_file_xml(&file, &settings)?;
        let domain = update::target(true)?
            .strip_suffix(WORKER)
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        ensure!(
            Command::new("/bin/launchctl")
                .args(["bootstrap", &domain])
                .arg(file)
                .status()?
                .success(),
            "Could not start test worker"
        );
        let agent = TestAgent {
            target: format!("{domain}/{label}"),
        };
        let wait = |connected: bool| -> Result<()> {
            for _ in 0..100 {
                let state = worker_connection(&dir, &agent.target)?;
                if state["running"] == true && state["connected"] == connected {
                    ensure!(state["assigned"] == false, "Unexpected assignment");
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            bail!("Expected connection state {connected}")
        };
        wait(false)?;
        for _ in 0..2 {
            let mut process = manager(&binary, &host)
                .env("GH_TOKEN", "offline")
                .env("GITTERUP_PROJECT", "example/project")
                .args(["serve", "--manager-only", "--port", "0"])
                .stdout(Stdio::null())
                .spawn()?;
            let result = wait(true);
            let _ = process.kill();
            process.wait()?;
            result?;
            wait(false)?;
        }
        drop(agent);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    fn check_role(url: &tauri::Url, role: Role) {
        use std::io::Read;
        let port = url.port().unwrap();
        let request = |route: &str| {
            let mut socket =
                std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(socket,"{route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-gitterup: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",url.fragment().unwrap()).unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            response
        };
        let status = request("GET /api/status");
        let state: Value = serde_json::from_str(status.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(state["managerOnly"], role == Role::ManagerOnly);
        assert_eq!(state["desktop"], true);
        assert_eq!(state["jobs"], json!([]));
        if role == Role::ManagerOnly {
            let refused = request("POST /api/jobs");
            assert!(
                refused.starts_with("HTTP/1.1 409") && refused.contains("Choose a paired computer")
            );
        }
    }

    fn check_login(role: Role) {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("gu-login-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let source = Path::new("../target/release/gitterup");
        install_binary(source, &dir).unwrap();
        let sample = json!({"app":{"id":0,"slug":"example","owner":{"login":"example"}},"installation":0,"project":"example/sample"});
        fs::write(dir.join("project.json"), sample.to_string()).unwrap();
        let mut settings: Value = plist::from_bytes(&service(&dir, role).unwrap()).unwrap();
        let label = format!(
            "app.gitterup.test.{}.{}",
            std::process::id(),
            role == Role::ManagerOnly
        );
        settings["Label"] = json!(label);
        let file = dir.join("test.plist");
        plist::to_file_xml(&file, &settings).unwrap();
        let uid = String::from_utf8(
            Command::new("/usr/bin/id")
                .arg("-u")
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let domain = format!("gui/{}", uid.trim());
        assert!(
            Command::new("/bin/launchctl")
                .args(["bootstrap", &domain])
                .arg(&file)
                .status()
                .unwrap()
                .success()
        );
        let agent = TestAgent {
            target: format!("{domain}/{label}"),
        };
        let read = || {
            for _ in 0..60 {
                if let Ok(url) = dashboard(&dir) {
                    return url;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            panic!("Temporary service did not open a dashboard");
        };
        let first = read();
        check_role(&first, role);
        assert!(
            Command::new("/bin/launchctl")
                .args(["kickstart", "-k", &agent.target])
                .status()
                .unwrap()
                .success()
        );
        let second = read();
        check_role(&second, role);
        assert!(first != second);
        assert!(dir.join("jobs.sqlite").exists());
        drop(agent);
        fs::remove_dir_all(dir).unwrap();
    }
}
} // mod macos_app

fn main() {
    #[cfg(target_os = "windows")]
    windows::run();
    #[cfg(target_os = "macos")]
    macos_app::run();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    panic!("GitterUp desktop currently supports macOS and Windows.");
}
