//! Loopback dashboard. The local launcher supplies a random secret in a URL fragment.
use crate::{Job, Manager, Scenario};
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
use std::time::Duration;

#[derive(RustEmbed)]
#[folder = "ui/dist"]
struct Assets;

#[derive(Clone)]
struct App {
    manager: Manager,
    projects: std::sync::Arc<Vec<Manager>>,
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
        let Some(manager) = app.projects.iter().find(|m| m.project == name) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        app.manager = manager.clone();
    } else if app.projects.len() > 1
        && req.method() != axum::http::Method::GET
        && req.uri().path() != "/api/computers"
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    req.extensions_mut().insert(app);
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; connect-src 'self' ws://127.0.0.1:*".parse().unwrap());
    res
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
    begin(app, Scenario::Check, false)
}
async fn project(axum::Extension(app): axum::Extension<App>) -> Result<Json<Job>, Error> {
    begin(app, Scenario::Project, false)
}
async fn remote(
    axum::Extension(app): axum::Extension<App>,
    Path(kind): Path<String>,
) -> Result<Json<Job>, Error> {
    match kind.as_str() {
        "check" => begin(app, Scenario::Check, true),
        "project" => begin(app, Scenario::Project, true),
        _ => Err((StatusCode::BAD_REQUEST, "Unknown check".into())),
    }
}
fn begin(app: App, scenario: Scenario, remote: bool) -> Result<Json<Job>, Error> {
    let (job, rx) = app.manager.start(scenario, remote).map_err(conflict)?;
    let j = job.clone();
    tokio::spawn(async move {
        if let Err(e) = app.manager.drive(j, rx).await {
            eprintln!("Could not save check: {e}");
        }
    });
    Ok(Json(job))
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
async fn watch(
    axum::Extension(app): axum::Extension<App>,
    Path(target): Path<String>,
) -> Result<StatusCode, Error> {
    match target.as_str() {
        "off" => app.manager.disable().map_err(conflict)?,
        "local" | "paired" | "queue-local" | "queue-paired" => app
            .manager
            .enable(target.ends_with("paired"), target.starts_with("queue-"))
            .await
            .map_err(conflict)?,
        _ => return Err((StatusCode::BAD_REQUEST, "Unknown computer".into())),
    }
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
        Change::Confirm { id, name } => m.computers.confirm(id, &name).map_err(conflict)?,
        Change::Cancel => m.computers.cancel().map_err(conflict)?,
        Change::Remove { id } => {
            let active = m.active.lock().unwrap();
            if active.is_some() || m.occupied_by().map_err(conflict)?.is_some() {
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
fn snapshot(app: &App) -> anyhow::Result<serde_json::Value> {
    let m = &app.manager;
    let projects = app.projects.iter().map(|m| &m.project).collect::<Vec<_>>();
    Ok(
        json!({"paused":m.paused()?,"projects":projects,"occupied":m.occupied_by()?,"watch":m.watch()?,"pairing":m.computers.status(),"worker":m.computers.worker().map(|w|json!({"id":w.id,"name":w.name,"online":w.online(),"capacity":w.capacity()})),"project":m.project,"jobs":m.jobs()?,"platform":"Ubuntu · ARM64"}),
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
        .route("/api/computers", get(networks).post(change))
        .route("/api/computers/{computer}/{action}", post(availability))
        .route("/api/watch/{target}", post(watch))
        .route("/api/status", get(state))
        .route("/api/events", get(events))
        .route("/api/remote/{kind}", post(remote))
        .route("/api/jobs", post(launch))
        .route("/api/project-check", post(project))
        .route("/api/jobs/{name}/cancel", post(cancel))
        .fallback(get(asset))
        .layer(middleware::from_fn_with_state(app.clone(), protect))
        .with_state(app)
}
/// Bind an authenticated dashboard on a local port. Returns socket and server errors.
pub(crate) async fn serve(
    managers: Vec<Manager>,
    port: u16,
    launcher: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    for manager in &managers {
        tokio::spawn(manager.clone().monitor());
    }
    let app = App {
        manager: managers[0].clone(),
        projects: managers.into(),
        host: listener.local_addr()?.to_string(),
        secret: uuid::Uuid::new_v4().simple().to_string(),
    };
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
    axum::serve(listener, routes(app)).await?;
    Ok(())
}
