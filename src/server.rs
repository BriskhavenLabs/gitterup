//! Loopback dashboard. The local launcher supplies a random secret in a URL fragment.
mod overview;
mod projects;
use crate::{Job, Manager, Scenario, Target};
use axum::{
    Json, Router,
    extract::{
        Path, Request, State,
        ws::{Message, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rust_embed::RustEmbed;
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
type PendingSetup = Arc<tokio::sync::Mutex<Option<(String, String)>>>;

#[derive(RustEmbed)]
#[folder = "ui/dist"]
struct Assets;

#[derive(Clone)]
struct App {
    manager: Manager,
    projects: Arc<RwLock<Vec<Manager>>>,
    connections: Option<PathBuf>,
    pending: PendingSetup,
    image_task: Arc<std::sync::Mutex<ImageTask>>,
    macos_task: Arc<std::sync::Mutex<ImageTask>>,
    revision: Arc<AtomicU64>,
    desktop: bool,
    host: String,
    secret: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    project: Option<String>,
}
async fn protect(
    State(mut app): State<App>,
    axum::extract::Query(scope): axum::extract::Query<Scope>,
    mut req: Request,
    next: Next,
) -> Response {
    let h = req.headers();
    if h.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(&app.host)
        || h.get(header::ORIGIN)
            .is_some_and(|s| s != &format!("http://{}", app.host))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.uri().path().starts_with("/api/") {
        let token = h.get("x-gitterup").and_then(|h| h.to_str().ok());
        let socket = req.uri().path() == "/api/events"
            && h.get("sec-websocket-protocol")
                .is_some_and(|v| v == &app.secret);
        if !socket && token != Some(app.secret.as_str()) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    if let Some(name) = scope.project {
        let Some(manager) = app
            .projects
            .read()
            .unwrap()
            .iter()
            .find(|m| m.project == name)
            .cloned()
        else {
            return StatusCode::FORBIDDEN.into_response();
        };
        app.manager = manager;
    } else if app.projects.read().unwrap().len() > 1
        && req.method() != axum::http::Method::GET
        && req.uri().path() != "/api/computers"
        && req.uri().path() != "/api/macos-image/prepare"
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let revision = (req.method() == axum::http::Method::POST).then(|| app.revision.clone());
    req.extensions_mut().insert(app);
    let mut res = next.run(req).await;
    // Two actions can cancel each other between WebSocket ticks. A tab that
    // fetched the intermediate state still needs the final snapshot.
    if let Some(revision) = revision
        && res.status().is_success()
    {
        revision.fetch_add(1, Ordering::Release);
    }
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; connect-src 'self' ws://127.0.0.1:*".parse().unwrap());
    res
}
// Only the Compose image includes a package. Never accept a path from the browser.
fn ubuntu_worker(manager: &Manager) -> Option<&'static str> {
    manager.computers.published?;
    if std::path::Path::new("/opt/universal.tar.gz").is_file() {
        return Some("universal");
    }
    match std::env::consts::ARCH {
        "aarch64" => Some("ARM64"),
        "x86_64" => Some("x64"),
        _ => None,
    }
}

async fn download_worker(axum::Extension(app): axum::Extension<App>) -> Response {
    let Some(arch) = ubuntu_worker(&app.manager) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = if arch == "universal" {
        "/opt/universal.tar.gz"
    } else {
        "/opt/worker.tar.gz"
    };
    let Ok(data) = tokio::fs::read(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let filename = format!("attachment; filename=gitterup-ubuntu-{arch}.tar.gz");
    (
        [
            (header::CONTENT_TYPE, "application/gzip"),
            (header::CONTENT_DISPOSITION, filename.as_str()),
        ],
        data,
    )
        .into_response()
}

async fn asset(uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let name = if path.is_empty() { "index.html" } else { path };
    let Some(asset) = Assets::get(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let typ = match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript",
        "css" => "text/css",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, typ)], asset.data.into_owned()).into_response()
}
type Error = (StatusCode, String);
fn conflict(e: anyhow::Error) -> Error {
    (StatusCode::CONFLICT, e.to_string())
}
async fn launch(axum::Extension(app): axum::Extension<App>) -> Result<Json<Job>, Error> {
    begin(app, Scenario::Check, Target::Local)
}
async fn workflows(
    axum::Extension(app): axum::Extension<App>,
) -> Result<Json<crate::github::inventory::Report>, Error> {
    app.manager.gh.inventory().await.map(Json).map_err(|error| {
        (
            StatusCode::CONFLICT,
            crate::github::Issue::warning(
                &error,
                "Could not list workflows. Check access and the .github/workflows folder.",
            ),
        )
    })
}
async fn report(
    axum::Extension(app): axum::Extension<App>,
    Path(days): Path<u32>,
) -> Result<Json<crate::report::Report>, Error> {
    if days > 3650 {
        return Err((StatusCode::BAD_REQUEST, "Choose at most 3650 days.".into()));
    }
    let manager = app.manager;
    tokio::task::spawn_blocking(move || crate::report::read(&manager, days, crate::now()))
        .await
        .ok()
        .and_then(Result::ok)
        .map(Json)
        .ok_or((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read check history.".into(),
        ))
}

async fn verify_access(axum::Extension(app): axum::Extension<App>) -> Result<StatusCode, Error> {
    app.manager.gh.verify_access().await.map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn project_setup(
    axum::Extension(app): axum::Extension<App>,
) -> Result<Json<serde_json::Value>, Error> {
    app.manager
        .gh
        .project_setup(&app.manager.project)
        .await
        .map(Json)
        .map_err(conflict)
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderChoice {
    revision: String,
    folder: String,
}
async fn project_folder(
    axum::Extension(app): axum::Extension<App>,
    Json(choice): Json<FolderChoice>,
) -> Result<Json<serde_json::Value>, Error> {
    app.manager
        .gh
        .preview_folder(&app.manager.project, &choice.revision, &choice.folder)
        .await
        .map(Json)
        .map_err(conflict)
}
async fn project(axum::Extension(app): axum::Extension<App>) -> Result<Json<Job>, Error> {
    begin(app, Scenario::Project, Target::Local)
}
async fn remote(
    axum::Extension(app): axum::Extension<App>,
    Path((id, kind)): Path<(uuid::Uuid, String)>,
) -> Result<Json<Job>, Error> {
    begin(app, manual_kind(&kind)?, Target::Worker(id))
}
async fn available(
    axum::Extension(app): axum::Extension<App>,
    Path((id, kind)): Path<(uuid::Uuid, String)>,
) -> Result<Json<Job>, Error> {
    begin(app, manual_kind(&kind)?, Target::Available(id))
}
async fn either(
    axum::Extension(app): axum::Extension<App>,
    Path((id, kind)): Path<(uuid::Uuid, String)>,
) -> Result<Json<Job>, Error> {
    begin(app, manual_kind(&kind)?, Target::Either(id))
}
fn manual_kind(kind: &str) -> Result<Scenario, Error> {
    match kind {
        "check" => Ok(Scenario::Check),
        "project" => Ok(Scenario::Project),
        _ => Err((StatusCode::BAD_REQUEST, "Unknown check".into())),
    }
}
fn begin(app: App, scenario: Scenario, target: Target) -> Result<Json<Job>, Error> {
    let (job, rx) = app
        .manager
        .reserve(scenario, target, None)
        .map_err(conflict)?;
    let j = job.clone();
    tokio::spawn(async move {
        if let Err(e) = app.manager.drive(j, rx).await {
            eprintln!("Could not save check: {e}");
        }
    });
    Ok(Json(job))
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QueueChoice {
    pub(crate) local: bool,
    pub(crate) worker: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) extras: Vec<uuid::Uuid>,
}
async fn enqueue(
    axum::Extension(app): axum::Extension<App>,
    Path(kind): Path<String>,
    Json(choice): Json<QueueChoice>,
) -> Result<Json<crate::waiting::Waiting>, Error> {
    app.manager
        .enqueue(
            manual_kind(&kind)?,
            choice.local,
            choice.worker,
            choice.extras,
        )
        .await
        .map(Json)
        .map_err(conflict)
}
async fn unqueue(
    axum::Extension(app): axum::Extension<App>,
    Path(id): Path<uuid::Uuid>,
) -> Result<StatusCode, Error> {
    app.manager.unqueue(id).map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn retry_cleanup(
    axum::Extension(app): axum::Extension<App>,
    Path(id): Path<String>,
) -> Result<StatusCode, Error> {
    app.manager.start_recovery(&id).map_err(conflict)?;
    Ok(StatusCode::ACCEPTED)
}
async fn cancel(
    axum::Extension(app): axum::Extension<App>,
    Path(id): Path<String>,
) -> Result<StatusCode, Error> {
    app.manager.cancel(&id).map_err(conflict)?;
    Ok(StatusCode::ACCEPTED)
}
async fn availability(
    axum::Extension(app): axum::Extension<App>,
    Path((computer, action)): Path<(String, String)>,
) -> Result<StatusCode, Error> {
    let paused = match action.as_str() {
        "pause" => true,
        "resume" => false,
        _ => return Err((StatusCode::BAD_REQUEST, "Choose pause or resume".into())),
    };
    app.manager
        .set_paused(&computer, paused)
        .map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerSchedule {
    primary: uuid::Uuid,
    extras: Vec<uuid::Uuid>,
    queue: bool,
    #[serde(default)]
    first: bool,
}

async fn watch_workers(
    axum::Extension(app): axum::Extension<App>,
    Json(choice): Json<WorkerSchedule>,
) -> Result<StatusCode, Error> {
    use crate::watch::Trigger;
    let trigger = match (choice.queue, choice.first) {
        (true, true) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "Choose one automatic trigger.".into(),
            ));
        }
        (true, false) => Trigger::Queue,
        (false, true) => Trigger::FirstAndChanges,
        (false, false) => Trigger::Changes,
    };
    app.manager
        .enable_workers(choice.primary, choice.extras, trigger)
        .await
        .map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn watch(
    axum::Extension(app): axum::Extension<App>,
    Path(target): Path<String>,
) -> Result<StatusCode, Error> {
    if target == "off" {
        app.manager.disable().map_err(conflict)?;
        return Ok(StatusCode::NO_CONTENT);
    }
    use crate::watch::Trigger;
    let (name, trigger) = if let Some(name) = target.strip_prefix("queue-") {
        (name, Trigger::Queue)
    } else if let Some(name) = target.strip_prefix("first-") {
        (name, Trigger::FirstAndChanges)
    } else {
        (target.as_str(), Trigger::Changes)
    };
    let choice = match name {
        "local" => Target::Local,
        name if name.starts_with("paired-") => Target::Worker(
            name[7..]
                .parse()
                .map_err(|_| (StatusCode::BAD_REQUEST, "Unknown computer".into()))?,
        ),
        _ => {
            let id = name
                .strip_prefix("either-")
                .and_then(|s| s.parse().ok())
                .ok_or((StatusCode::BAD_REQUEST, "Unknown computer".into()))?;
            Target::Either(id)
        }
    };
    app.manager
        .enable(choice, trigger)
        .await
        .map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Change {
    Invite {
        name: String,
        ip: Option<std::net::Ipv4Addr>,
    },
    Confirm {
        id: uuid::Uuid,
        name: String,
    },
    Cancel,
    Remove {
        id: uuid::Uuid,
    },
}
async fn networks(axum::Extension(app): axum::Extension<App>) -> Json<Vec<std::net::Ipv4Addr>> {
    Json(app.manager.computers.networks())
}
async fn change(
    axum::Extension(app): axum::Extension<App>,
    Json(change): Json<Change>,
) -> Result<StatusCode, Error> {
    let m = &app.manager;
    match change {
        Change::Invite { name, ip } => m.computers.begin(name, ip).await.map_err(conflict)?,
        Change::Confirm { id, name } => {
            m.computers.confirm(id, &name).map_err(conflict)?;
            for project in app.projects.read().unwrap().iter() {
                let _ = project.enable_default_queue();
            }
        }
        Change::Cancel => m.computers.cancel().map_err(conflict)?,
        Change::Remove { id } => {
            let active = m.active.lock().unwrap();
            if active.contains_key(&Some(id))
                || m.occupancy()
                    .map_err(conflict)?
                    .contains_key(&id.to_string())
            {
                return Err((
                    StatusCode::CONFLICT,
                    "Finish the current check and cleanup before removing a computer.".into(),
                ));
            }
            m.computers.remove(id).map_err(conflict)?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
impl App {
    fn add_projects(&self, root: &std::path::Path, org: &str) -> anyhow::Result<()> {
        let discovered = crate::organizations::projects(root)?;
        let mut projects = self.projects.write().unwrap();
        for (project, gh) in discovered {
            if !project
                .split_once('/')
                .is_some_and(|(owner, _)| owner.eq_ignore_ascii_case(org))
                || projects
                    .iter()
                    .any(|m| m.project.eq_ignore_ascii_case(&project))
            {
                continue;
            }
            let manager = Manager {
                project,
                gh,
                ..self.manager.clone()
            };
            let _ = manager.enable_default_queue();
            projects.push(manager);
        }
        projects.sort_by_key(|m| m.project.to_ascii_lowercase());
        Ok(())
    }
}

// Only import previously saved selections. The manager never receives an
// installer key from a caller and existing project managers stay in place.
async fn load_organization(
    axum::Extension(app): axum::Extension<App>,
    Path(org): Path<String>,
) -> Result<StatusCode, Error> {
    if !crate::connection::compose_storage()
        || app.manager.computers.published.is_none()
        || !crate::organizations::valid(&org)
    {
        return Err((StatusCode::FORBIDDEN, "Use the Compose app manager.".into()));
    }
    let root = app
        .connections
        .as_ref()
        .ok_or_else(|| (StatusCode::FORBIDDEN, "Connect an app first.".into()))?;
    let _writer = crate::organizations::writer(root).map_err(conflict)?;
    app.add_projects(root, &org).map_err(conflict)?;
    if !app.projects.read().unwrap().iter().any(|m| {
        m.project
            .split_once('/')
            .is_some_and(|(owner, _)| owner.eq_ignore_ascii_case(&org))
    }) {
        return Err((
            StatusCode::CONFLICT,
            "Finish setup for this organization first.".into(),
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn organization_suggestions() -> Result<Json<serde_json::Value>, Error> {
    let orgs = crate::setup::local_gh_orgs().await;
    Ok(Json(json!({"orgs": orgs})))
}

async fn organization(
    axum::Extension(app): axum::Extension<App>,
    Path(org): Path<String>,
) -> Result<Json<serde_json::Value>, Error> {
    begin_organization(app, org, true).await
}

async fn organization_link(
    axum::Extension(app): axum::Extension<App>,
    Path(org): Path<String>,
) -> Result<Json<serde_json::Value>, Error> {
    begin_organization(app, org, false).await
}

async fn begin_organization(
    app: App,
    org: String,
    open_default: bool,
) -> Result<Json<serde_json::Value>, Error> {
    if app.manager.computers.published.is_some() {
        return Err((
            StatusCode::FORBIDDEN,
            "Use the Compose setup service to register an organization.".into(),
        ));
    }
    let root = app
        .connections
        .clone()
        .ok_or_else(|| (StatusCode::FORBIDDEN, "Connect a GitHub App first.".into()))?;
    match crate::setup::check_github_org(&org).await {
        Ok(true) => (),
        Ok(false) => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!(
                    "GitHub organization “{org}” was not found. Check the spelling and try again."
                ),
            ));
        }
        Err(error) => return Err((StatusCode::BAD_REQUEST, error.to_string())),
    }
    let mut pending = app.pending.lock().await;
    let url = if let Some((owner, url)) = pending.as_ref() {
        if !owner.eq_ignore_ascii_case(&org) {
            return Err((StatusCode::CONFLICT,"Finish the current setup or wait ten minutes before connecting another organization.".into()));
        }
        url.clone()
    } else {
        let (url, session) = crate::setup::begin(root.clone(), Some(org.clone()), false, true)
            .await
            .map_err(conflict)?;
        *pending = Some((org.clone(), url.clone()));
        let dashboard = app.clone();
        tokio::spawn(async move {
            if session.await.is_ok() && dashboard.add_projects(&root, &org).is_err() {
                eprintln!(
                    "Could not load the new connection. Check the saved GitHub registrations."
                );
            }
            *dashboard.pending.lock().await = None;
        });
        url
    };
    drop(pending);
    if app.desktop && open_default {
        // Only the explicit Open default browser button requests this handoff.
        let opened = tokio::process::Command::new("/usr/bin/open")
            .arg(&url)
            .status()
            .await
            .is_ok_and(|s| s.success());
        if opened {
            return Ok(Json(json!({"opened":true})));
        }
    }
    Ok(Json(json!({"url":url})))
}

#[derive(Default, serde::Serialize)]
struct ImageTask {
    busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<String>,
    error: Option<String>,
}
fn local_image(app: &App) -> bool {
    app.desktop && !app.manager.manager_only && app.manager.image == "gitterup-base"
}

fn local_macos_host(app: &App) -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
        && app.desktop
        && !app.manager.manager_only
}

async fn prepare_macos_image(axum::Extension(app): axum::Extension<App>) -> Result<StatusCode, Error> {
    if !local_macos_host(&app) {
        return Err((
            StatusCode::FORBIDDEN,
            "Enable macOS builds on an Apple Silicon Mac.".into(),
        ));
    }
    let (qualified, ready, reason) = crate::preflight::macos_qualification_fast();
    if !qualified {
        return Err((
            StatusCode::CONFLICT,
            reason.unwrap_or_else(|| "This Mac does not qualify for macOS builds.".into()),
        ));
    }
    if ready {
        return Ok(StatusCode::NO_CONTENT);
    }
    {
        let mut task = app.macos_task.lock().unwrap();
        if task.busy {
            return Err((
                StatusCode::CONFLICT,
                "macOS build setup is already running.".into(),
            ));
        }
        task.busy = true;
        task.stage = Some("Starting macOS build setup…".into());
        task.error = None;
    }
    app.revision.fetch_add(1, Ordering::Release);
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let result: anyhow::Result<()> = async {
            let exe = std::env::current_exe()?;
            let mut child = tokio::process::Command::new(exe)
                .args(["--data"])
                .arg(&app.manager.computers.root)
                .arg("prepare-macos")
                .env_remove("GH_TOKEN")
                .env_remove("GITHUB_TOKEN")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()?;
            let mut reason: Option<String> = None;
            if let Some(stderr) = child.stderr.take() {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    let label = match trimmed {
                        "Downloading Tart…" => Some("Downloading Tart…"),
                        "Downloading macOS base image…" => Some("Downloading macOS base image…"),
                        "Booting temporary macOS computer…" => {
                            Some("Booting temporary macOS computer…")
                        }
                        "Installing GitHub Actions runner…" => {
                            Some("Installing GitHub Actions runner…")
                        }
                        "Sealing macOS base image…" => Some("Sealing macOS base image…"),
                        "macOS build computer is ready."
                        | "macOS build computer is already ready." => {
                            Some("macOS build computer is ready.")
                        }
                        _ => None,
                    };
                    if let Some(stage) = label {
                        app.macos_task.lock().unwrap().stage = Some(stage.into());
                        app.revision.fetch_add(1, Ordering::Release);
                    } else if reason.is_none() {
                        reason = trimmed.strip_prefix("Error: ").map(str::to_owned);
                    }
                }
            }
            let status = child.wait().await?;
            anyhow::ensure!(
                status.success(),
                "{}",
                reason.as_deref().unwrap_or(
                    "macOS build setup did not finish. Check disk space and your internet connection, then retry."
                )
            );
            Ok(())
        }
        .await;
        let mut task = app.macos_task.lock().unwrap();
        task.busy = false;
        task.stage = None;
        task.error = result.err().map(|e| e.to_string());
        app.revision.fetch_add(1, Ordering::Release);
    });
    Ok(StatusCode::ACCEPTED)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageRequest {
    current: String,
    previous: Option<String>,
}
async fn change_image(
    axum::Extension(app): axum::Extension<App>,
    Path(action): Path<String>,
    Json(request): Json<ImageRequest>,
) -> Result<StatusCode, Error> {
    if !local_image(&app) {
        return Err((
            StatusCode::FORBIDDEN,
            "Manage images on the worker computer.".into(),
        ));
    }
    let op = match action.as_str() {
        "update" => crate::images::Action::Update,
        "rollback" => crate::images::Action::Rollback,
        "cleanup" => crate::images::Action::Cleanup,
        _ => return Err((StatusCode::BAD_REQUEST, "Unknown image operation.".into())),
    };
    {
        let mut task = app.image_task.lock().unwrap();
        if task.busy {
            return Err((
                StatusCode::CONFLICT,
                "Another image change is running.".into(),
            ));
        }
        task.busy = true;
        task.error = None;
    }
    tokio::spawn(async move {
        let result = crate::images::run(
            &app.manager.computers.root,
            &app.manager.image,
            op,
            Some((&request.current, request.previous.as_deref())),
        )
        .await;
        let mut task = app.image_task.lock().unwrap();
        task.busy = false;
        task.error = result.err().map(|e| e.to_string());
        app.revision.fetch_add(1, Ordering::Release);
    });
    Ok(StatusCode::ACCEPTED)
}

fn snapshot(app: &App) -> anyhow::Result<serde_json::Value> {
    let revision = app.revision.load(Ordering::Acquire);
    let m = &app.manager;
    let watch = m.watch()?;
    let last_scan = watch.as_ref().and_then(|w| m.last_scan(w));
    let (jobs, recovering, reserved, paused, occupancy) = {
        let active = m.active.lock().unwrap();
        let mut jobs = m.jobs()?;
        let mut recovering = Vec::new();
        for r in active.values().filter(|r| r.project_key == m.storage_key()) {
            if r.saving {
                if let Some(job) = jobs.iter_mut().find(|j| j.name == r.job) {
                    job.stage = "saving".into();
                    job.finished = None;
                    job.cleanup = "pending".into();
                }
            } else if r.stop.is_none() {
                recovering.push(r.job.clone());
            }
        }
        // Sample pause and reservation state together so a drain cannot
        // overlook a reservation that is still saving its result.
        let reserved = active
            .keys()
            .map(|id| crate::computer_key(*id))
            .collect::<Vec<_>>();
        (jobs, recovering, reserved, m.paused()?, m.occupancy()?)
    };
    let image = if local_image(app) {
        let task = app.image_task.lock().unwrap();
        match crate::images::summary(&m.computers.root) {
            Ok(info) => json!({"info":info,"task":&*task}),
            Err(e) => json!({"error":e.to_string()}),
        }
    } else {
        serde_json::Value::Null
    };
    let macos_image = if local_macos_host(app) {
        let (qualified, ready, reason) = crate::preflight::macos_qualification_fast();
        let task = app.macos_task.lock().unwrap();
        json!({"qualified":qualified,"ready":ready,"reason":reason,"task":&*task})
    } else {
        serde_json::Value::Null
    };
    let catalog = app.projects.read().unwrap();
    let projects = catalog.iter().map(|m| &m.project).collect::<Vec<_>>();
    let catalog_keys = catalog.iter().map(Manager::storage_key).collect::<Vec<_>>();
    let mut all_jobs = m.fleet_jobs(&catalog_keys, 50)?;
    {
        let active = m.active.lock().unwrap();
        for r in active.values() {
            if r.saving
                && let Some(job) = all_jobs.iter_mut().find(|j| j.name == r.job)
            {
                job.stage = "saving".into();
                job.finished = None;
                job.cleanup = "pending".into();
            }
        }
    }
    let host_name = crate::link::pairing::local_hostname();
    let mut overview = overview::read(&catalog, &m.active)?;
    let waiting = m.waiting()?;
    let allowed = m.allowed()?;
    let local_capacity =
        (local_image(app) || allowed.local || overview.iter().any(|p| p.waiting_here()))
            .then(|| crate::link::Capacity::current(false));
    let workers = m
        .computers
        .workers()
        .into_iter()
        .map(overview::Worker::from)
        .collect::<Vec<_>>();
    for project in &mut overview {
        project.check_queue(local_capacity.as_ref(), &workers, &paused, |key| {
            occupancy.contains_key(key) || reserved.iter().any(|id| id == key)
        });
    }
    // Existing clients see only the selected computer. Showing an unapproved
    // computer before selection grants no permissions.
    // A revoked worker may still have a check to cancel or clean up.
    let additional = m.additional()?;
    let assigned = jobs
        .iter()
        .filter(|j| j.cleanup != "clean")
        .filter_map(|j| j.worker_id)
        .find(|id| !additional.contains(id));
    let worker = match assigned.or(allowed.worker) {
        Some(id) => workers.iter().find(|w| w.id == id),
        None => workers.first(),
    };
    Ok(
        json!({"hostName":host_name,"allJobs":all_jobs,"additional":additional,"ubuntuWorker":ubuntu_worker(m),"workers":workers,"allowed":allowed,"image":image,"macosImage":macos_image,"revision":revision,"checksDisabled":m.checks_disabled()?,"managerOnly":m.manager_only,"container":m.computers.published.is_some(),"recovering":recovering,"addProject":app.connections.is_some(),"addOrganization":app.connections.is_some() && m.computers.published.is_none(),"desktop":app.desktop,"paused":paused,"reserved":reserved,"projects":projects,"overview":overview,"localCapacity":local_capacity,"waiting":waiting,"occupancy":occupancy,"watch":watch,"lastScan":last_scan,"pairing":m.computers.status(),"worker":worker,"project":m.project,"jobs":jobs,"platform":"Ubuntu"}),
    )
}
async fn state(
    axum::Extension(app): axum::Extension<App>,
) -> Result<Json<serde_json::Value>, Error> {
    Ok(Json(snapshot(&app).map_err(conflict)?))
}
async fn events(axum::Extension(app): axum::Extension<App>, ws: WebSocketUpgrade) -> Response {
    ws.protocols([app.secret.clone()]).on_upgrade(move|mut socket|async move{
        let mut last=String::new();
        let mut tick=tokio::time::interval(Duration::from_millis(600));
        loop{
            tokio::select!{
                msg=socket.recv()=>if matches!(msg,None|Some(Err(_))|Some(Ok(Message::Close(_)))){break},
                _=tick.tick()=>{
                    let Ok(data)=snapshot(&app) else{break};
                    let text=data.to_string();
                    if text!=last{
                        if socket.send(Message::Text(text.clone().into())).await.is_err(){break}
                        last=text;
                    }
                }
            }
        }
    })
}
fn routes(app: App) -> Router {
    Router::new()
        .route("/api/projects/available", get(projects::available))
        .route("/api/projects/connect", post(projects::connect))
        .route("/api/projects/checks/{mode}", post(projects::access))
        .route("/api/projects/manual", post(projects::manual))
        .route("/api/available/{id}/{kind}", post(available))
        .route("/api/projects/computers", post(projects::computers))
        .route("/api/organizations/suggestions", get(organization_suggestions))
        .route("/api/organizations/{name}", post(organization))
        .route("/api/organizations/{name}/link", post(organization_link))
        .route("/api/organizations/{name}/load", post(load_organization))
        .route("/api/ubuntu-worker", get(download_worker))
        .route("/api/computers", get(networks).post(change))
        .route("/api/computers/{computer}/{action}", post(availability))
        .route("/api/watch/workers", post(watch_workers))
        .route("/api/watch/{target}", post(watch))
        .route("/api/image/{action}", post(change_image))
        .route("/api/macos-image/prepare", post(prepare_macos_image))
        .route("/api/report/{days}", get(report))
        .route("/api/status", get(state))
        .route("/api/events", get(events))
        .route("/api/remote/{id}/{kind}", post(remote))
        .route("/api/either/{id}/{kind}", post(either))
        .route("/api/waiting/{kind}", post(enqueue))
        .route("/api/waiting/{id}/cancel", post(unqueue))
        .route("/api/jobs", post(launch))
        .route("/api/workflows", get(workflows))
        .route(
            "/api/project-setup",
            get(project_setup).post(project_folder),
        )
        .route("/api/projects/verify", post(verify_access))
        .route("/api/project-check", post(project))
        .route("/api/jobs/{name}/cleanup", post(retry_cleanup))
        .route("/api/jobs/{name}/cancel", post(cancel))
        .fallback(get(asset))
        .layer(middleware::from_fn_with_state(app.clone(), protect))
        .with_state(app)
}
/// Serve the project managers on the given port. Compose publishes this listener
/// on host loopback. Native mode binds directly to loopback. Optional paths store
/// the private launcher link and organization settings. Returns file or socket errors.
pub(crate) async fn serve(
    managers: Vec<Manager>,
    port: u16,
    container: bool,
    launcher: Option<std::path::PathBuf>,
    connections: Option<PathBuf>,
) -> anyhow::Result<()> {
    let listener =
        tokio::net::TcpListener::bind((if container { "0.0.0.0" } else { "127.0.0.1" }, port))
            .await?;
    for manager in &managers {
        let _ = manager.enable_default_queue();
    }
    let app = App {
        manager: managers[0].clone(),
        projects: Arc::new(RwLock::new(managers)),
        desktop: launcher.is_some() && !container,
        connections,
        pending: Default::default(),
        image_task: Default::default(),
        macos_task: Default::default(),
        revision: Default::default(),
        host: format!("127.0.0.1:{}", listener.local_addr()?.port()),
        secret: uuid::Uuid::new_v4().simple().to_string(),
    };
    tokio::spawn(crate::watch::monitor(app.projects.clone()));
    let address = format!("http://{}/#{}", app.host, app.secret);
    if let Some(path) = launcher {
        use std::io::Write;
        let tmp = path.with_extension(uuid::Uuid::new_v4().simple().to_string());
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(address.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(tmp, path)?;
    } else {
        println!("{address}");
    }
    if let Some(dir) = &app.manager.service_root {
        crate::service_ready(dir, "manager")?;
    }
    axum::serve(listener, routes(app)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Selection;
    #[test]
    fn adding_a_connection_preserves_the_current_project_and_history() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let first = json!({"app":{"id":1,"owner":{"login":"example"},"slug":"first"},"installation":10,"project":"example/site","ids":{"example/site":11}});
        std::fs::write(root.join("project.json"), first.to_string()).unwrap();
        let mut manager = crate::tests::fixture();
        let (project, gh) = crate::organizations::projects(&root).unwrap().remove(0);
        manager.project = project;
        manager.gh = gh;
        let mut previous = Job::new(&manager.project, Scenario::Check);
        previous.cleanup = "clean".into();
        manager.save(&previous).unwrap();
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
        let dir = crate::organizations::folder(&root, Some("another"), true).unwrap();
        let mut next:Selection=serde_json::from_value(json!({"app":{"id":2,"owner":{"login":"another"},"slug":"second"},"installation":10,"project":"another/site","ids":{"another/site":22}})).unwrap();
        assert!(crate::organizations::validate(&root, &dir, &next).is_err());
        next.installation = 20;
        crate::organizations::validate(&root, &dir, &next).unwrap();
        std::fs::write(dir.join("project.json"), serde_json::to_vec(&next).unwrap()).unwrap();
        app.add_projects(&root, "another").unwrap();
        app.add_projects(&root, "another").unwrap();
        let original = snapshot(&app).unwrap();
        assert_eq!(original["project"], "example/site");
        assert_eq!(
            original["projects"],
            json!(["another/site", "example/site"])
        );
        assert_eq!(original["jobs"][0]["name"], previous.name);
        let other = app.projects.read().unwrap()[0].clone();
        assert!(other.jobs().unwrap().is_empty());
        assert!(other.watch().unwrap().is_some());
        assert!(Arc::ptr_eq(&app.manager.active, &other.active));
        let mut reinstalled = app.manager.clone();
        let mut selection = Selection::load(&root).unwrap();
        selection.installation = 99;
        reinstalled.gh = crate::Github::installed(selection).unwrap();
        assert!(reinstalled.jobs().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
