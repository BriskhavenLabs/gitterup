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
    host: String,
    secret: String,
}
async fn protect(State(app): State<App>, req: Request, next: Next) -> Response {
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
async fn launch(State(app): State<App>) -> Result<Json<Job>, Error> {
    begin(app, Scenario::Check, false)
}
async fn project(State(app): State<App>) -> Result<Json<Job>, Error> {
    begin(app, Scenario::Project, false)
}
async fn remote(State(app): State<App>, Path(kind): Path<String>) -> Result<Json<Job>, Error> {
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
async fn cancel(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode, Error> {
    app.manager.cancel(&id).map_err(conflict)?;
    Ok(StatusCode::ACCEPTED)
}
async fn watch(State(app): State<App>, Path(target): Path<String>) -> Result<StatusCode, Error> {
    match target.as_str() {
        "off" => app.manager.disable().map_err(conflict)?,
        "local" | "paired" => app
            .manager
            .enable(target == "paired")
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
async fn networks(State(app): State<App>) -> Json<Vec<std::net::Ipv4Addr>> {
    Json(app.manager.computers.networks())
}
async fn change(State(app): State<App>, Json(change): Json<Change>) -> Result<StatusCode, Error> {
    let m = &app.manager;
    match change {
        Change::Invite { name, ip } => m.computers.begin(name, ip).await.map_err(conflict)?,
        Change::Confirm { id, name } => m.computers.confirm(id, &name).map_err(conflict)?,
        Change::Cancel => m.computers.cancel().map_err(conflict)?,
        Change::Remove { id } => {
            let active = m.active.lock().unwrap();
            if active.is_some()
                || m.jobs()
                    .map_err(conflict)?
                    .iter()
                    .any(|j| j.cleanup != "clean")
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
fn snapshot(m: &Manager) -> anyhow::Result<serde_json::Value> {
    Ok(
        json!({"watch":m.watch()?,"pairing":m.computers.status(),"worker":m.computers.worker().map(|w|json!({"id":w.id,"name":w.name,"online":w.online(),"capacity":w.capacity()})),"project":m.project,"jobs":m.jobs()?,"platform":"Ubuntu · ARM64"}),
    )
}
async fn state(State(app): State<App>) -> Result<Json<serde_json::Value>, Error> {
    Ok(Json(snapshot(&app.manager).map_err(conflict)?))
}
async fn events(State(app): State<App>, ws: WebSocketUpgrade) -> Response {
    ws.protocols([app.secret]).on_upgrade(move|mut socket|async move{
        let mut last=String::new();
        let mut tick=tokio::time::interval(Duration::from_millis(600));
        loop{
            tokio::select!{
                msg=socket.recv()=>if matches!(msg,None|Some(Err(_))|Some(Ok(Message::Close(_)))){break},
                _=tick.tick()=>{
                    let Ok(data)=snapshot(&app.manager) else{break};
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
    manager: Manager,
    port: u16,
    launcher: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    tokio::spawn(manager.clone().monitor());
    let app = App {
        manager,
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
