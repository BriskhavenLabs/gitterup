//! Temporary local setup pages. Only GitHub receives the registration form.
use crate::{
    Scenario,
    connection::{Registration, Selection, client, save_key},
    github::{Github, SOURCE, WORKFLOW, WorkflowIssue},
};
use anyhow::{Result, ensure};
use axum::{
    Form, Router,
    extract::{Query, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone)]
struct Setup {
    desktop: bool,
    adding: bool,
    base: PathBuf,
    host: String,
    root: PathBuf,
    path: String,
    state: String,
    org: Option<String>,
    used: Arc<AtomicBool>,
    expires: tokio::time::Instant,
    done: Arc<tokio::sync::Notify>,
}
fn safe(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn page(title: &str, body: &str) -> Response {
    Html(format!(r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>GitterUp · {title}</title>
<style>body{{overflow-wrap:anywhere;margin:9vh auto;padding:0 24px;max-width:520px;font:17px/1.55 system-ui;color:#25231f;background:#faf9f5}}strong{{color:#a6360b}}textarea{{width:100%;box-sizing:border-box;background:white;padding:12px;border-radius:10px}}summary{{cursor:pointer;font-weight:bold}}h1{{line-height:1.15}}button,a,select{{display:block;width:100%;box-sizing:border-box;border:1px solid #cbc4bd;border-radius:12px;padding:14px;margin:16px 0;font:inherit;color:inherit;cursor:pointer;text-align:center}}button,a{{background:#ff762f;border:0;font-weight:700;text-decoration:none}}a+form button{{background:#e7e4df}}</style>
<strong>GitterUp</strong><h1>{title}</h1>{body}</html>"#)).into_response()
}
async fn protect(State(s): State<Setup>, req: Request, next: Next) -> Response {
    if tokio::time::Instant::now() >= s.expires {
        return StatusCode::GONE.into_response();
    }
    if req.headers().get(header::HOST).is_none_or(|v| v != &s.host)
        || (req.method() == "POST"
            && req
                .headers()
                .get(header::ORIGIN)
                .is_none_or(|v| v != &format!("http://{}", s.host)))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY,"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'self' https://github.com".parse().unwrap());
    res
}
impl Setup {
    fn registration(&self) -> Result<Registration> {
        let app: Registration =
            serde_json::from_slice(&std::fs::read(self.root.join("app.json"))?)?;
        ensure!(
            safe(&app.slug) && safe(&app.owner.login),
            "Invalid registration"
        );
        Ok(app)
    }
    fn manifest(&self) -> serde_json::Value {
        json!({"name":format!("GitterUp-{}",&Uuid::new_v4().simple().to_string()[..10]),"url":"https://github.com",
            "redirect_url":format!("http://{}/callback",self.host),"public":false,
            "hook_attributes":{"active":false},
            "default_permissions":{"contents":"read","actions":"write","administration":"write"}})
    }
    fn claim(&self, callback: &Callback) -> bool {
        tokio::time::Instant::now() < self.expires
            && !self.root.join("app.json").exists()
            && callback.state == self.state
            && safe(&callback.code)
            && !self.used.swap(true, Ordering::SeqCst)
    }
    async fn convert(&self, code: &str) -> Result<()> {
        #[derive(Deserialize)]
        struct Created {
            pem: String,
            #[serde(flatten)]
            app: Registration,
        }
        let created: Created = client()?
            .post(format!(
                "https://api.github.com/app-manifests/{code}/conversions"
            ))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let app = created.app;
        ensure!(
            safe(&app.slug)
                && safe(&app.owner.login)
                && self
                    .org
                    .as_ref()
                    .is_none_or(|org| org.eq_ignore_ascii_case(&app.owner.login)),
            "Unexpected owner"
        );
        save_key(app.id, &created.pem)?;
        self.write("app.json", &app)
    }
    fn write(&self, name: &str, value: &impl serde::Serialize) -> Result<()> {
        let temp = self.root.join(Uuid::new_v4().to_string());
        std::fs::write(&temp, serde_json::to_vec(value)?)?;
        std::fs::rename(temp, self.root.join(name))?;
        Ok(())
    }
}
async fn start(State(s): State<Setup>) -> Response {
    if s.root.join("app.json").exists() {
        let Ok(app) = s.registration() else {
            return page(
                "Can’t read the connection",
                "Check the saved registration before continuing.",
            );
        };
        return page(
            "Choose what to share",
            &format!(
                r#"<p>Install the private app on <b>{}</b>. Choose <b>Only select repositories</b> and pick trusted private test projects. If GitHub needs approval, ask an organization owner to approve the installation. You can resume later.</p>
<a href="https://github.com/apps/{}/installations/new" target="_blank" rel="noopener noreferrer">Install on GitHub ↗</a>
<form method="post" action="{}/projects"><button>Find my projects</button></form>"#,
                app.owner.login, app.slug, s.path
            ),
        );
    }
    let owner = s.org.as_deref().unwrap_or("your personal account");
    let prefix = s
        .org
        .as_ref()
        .map(|org| format!("/organizations/{org}"))
        .unwrap_or_default();
    let manifest = s
        .manifest()
        .to_string()
        .replace('&', "&amp;")
        .replace(char::from(39), "&#39;")
        .replace('<', "&lt;");
    page(
        "Connect GitHub",
        &format!(
            r#"<p>Create a private GitHub App for <b>{owner}</b>. On the next screen, confirm the name. Then choose which projects it can reach.</p>
<p>GitterUp reads code, starts and stops checks, and registers temporary machines. GitHub groups machine registration under broad repository administration access. Only share trusted test projects.</p>
<p>The app key stays in this Mac’s Keychain.</p><form action="https://github.com{prefix}/settings/apps/new?state={}" method="post"><input type="hidden" name="manifest" value='{manifest}'><button>Continue to GitHub ↗</button></form>"#,
            s.state
        ),
    )
}
#[derive(Deserialize)]
struct Callback {
    state: String,
    code: String,
}
async fn callback(State(s): State<Setup>, Query(c): Query<Callback>) -> Response {
    if !s.claim(&c) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if s.convert(&c.code).await.is_err() {
        return page(
            "Connection incomplete",
            "Check GitHub for a newly created app and remove the unused registration before restarting setup. Check that your login Keychain is unlocked.",
        );
    }
    Redirect::to(&s.path).into_response()
}
async fn projects(State(s): State<Setup>) -> Response {
    let Ok(app) = s.registration() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let retry = format!(
        r#"<p>Check the app installation and project access on GitHub.</p><a href="{}">Try again</a>"#,
        s.path
    );
    let Ok((_, names)) = app.projects().await else {
        return page("Can’t reach your projects", &retry);
    };
    if names.is_empty() {
        return page("No active private projects yet", &retry);
    }
    picker(&names, &s.path)
}
fn picker(names: &[(String, u64)], path: &str) -> Response {
    let options:String=names.iter().map(|(n,id)| format!(r#"<label style="display:block;padding:8px"><input type="checkbox" name="project" value="{id}"> {n}</label>"#)).collect();
    let count = names.len();
    let all = hidden(names);
    page(
        "Choose projects",
        &format!(
            r#"<p>Private projects available <b>{count}</b></p><p>Choose only projects you trust. We’ll check their setup without running any jobs.</p>
<form method="post" action="{path}/choose">{options}<button>Review selection</button></form>
<form method="post" action="{path}/choose">{all}<button>Review all listed projects</button></form>"#
        ),
    )
}

fn review(names: &[(String, u64)], path: &str) -> Response {
    let count = names.len();
    let list: String = names
        .iter()
        .map(|(n, id)| format!(r#"<li>{n}<input type="hidden" name="project" value="{id}"></li>"#))
        .collect();
    page(
        "Connect these projects?",
        &format!(
            r#"<p>Projects selected <b>{count}</b></p><p>Anyone with access to this dashboard can run checks for these projects. New projects stay disconnected until you choose them.</p>
<form method="post" action="{path}/choose"><ul>{list}</ul><button name="confirm" value="yes">Connect</button></form>
<form method="post" action="{path}/projects"><button>Change selection</button></form>"#
        ),
    )
}

fn preview() -> String {
    let filename = format!(".github/workflows/{WORKFLOW}");
    let text = SOURCE
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<details><summary>Preview the starter check</summary>
<p><code>{filename}</code></p>
<textarea aria-label="Starter check" rows="12" readonly>{text}</textarea></details>
"#
    )
}

fn hidden(names: &[(String, u64)]) -> String {
    names
        .iter()
        .map(|(_, id)| format!(r#"<input type="hidden" name="project" value="{id}">"#))
        .collect()
}
fn starter(project: &str, branch: &str, path: &str, choices: &[(String, u64)]) -> Result<String> {
    ensure!(crate::github::valid_repo(project), "Invalid project");
    let filename = format!(".github/workflows/{WORKFLOW}");
    let mut url = reqwest::Url::parse(&format!("https://github.com/{project}/new/"))?;
    url.path_segments_mut().unwrap().pop_if_empty().push(branch);
    url.query_pairs_mut()
        .append_pair("filename", &filename)
        .append_pair("value", SOURCE);
    let editor = url.as_str().replace('&', "&amp;");
    let fields = hidden(choices);
    let preview = preview();
    Ok(format!(
        r#"<p>GitHub couldn’t find a machine check in <b>{project}</b>. This file lets GitterUp start a small test when you ask. It doesn’t read your code, publish anything or run automatically.</p>
{preview}
<p>Open the editor and review the file. If the editor is empty, copy the preview above. Save it using your usual review process. If the file already exists, keep it and check access instead.</p>
<a target="_blank" rel="noopener noreferrer" href="{editor}">Review on GitHub ↗</a>
<p>Once the file is on the default branch, return here.</p>
<form method="post" action="{path}/choose">{fields}<button>Check again</button></form>"#
    ))
}

type Projects = Vec<(String, u64)>;

// Resolve exactly the submitted repository IDs against the fresh list. The
// order comes from discovery, including when the form fields arrive out of order.
fn selection(
    names: &[(String, u64)],
    fields: Vec<(String, String)>,
) -> Result<(Projects, bool), StatusCode> {
    let mut ids = std::collections::HashSet::new();
    let mut confirmed = false;
    for (key, value) in fields {
        match key.as_str() {
            "project" => {
                let id = value.parse::<u64>().map_err(|_| StatusCode::BAD_REQUEST)?;
                if !ids.insert(id) {
                    return Err(StatusCode::BAD_REQUEST);
                }
            }
            "confirm" if !confirmed && value == "yes" => confirmed = true,
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }
    let choices = names
        .iter()
        .filter(|(_, id)| ids.remove(id))
        .cloned()
        .collect();
    if !ids.is_empty() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((choices, confirmed))
}

async fn choose(State(s): State<Setup>, Form(fields): Form<Vec<(String, String)>>) -> Response {
    let Ok(app) = s.registration() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok((installation, names)) = app.projects().await else {
        return page("Access changed", "Go back and refresh your projects.");
    };
    let (choices, confirmed) = match selection(&names, fields) {
        Ok(value) => value,
        Err(StatusCode::FORBIDDEN) => {
            return page(
                "Project access changed",
                &format!(
                    r#"<p>Review your current projects before connecting.</p><form method="post" action="{}/projects"><button>Refresh projects</button></form>"#,
                    s.path
                ),
            );
        }
        Err(status) => return status.into_response(),
    };
    if choices.is_empty() {
        return picker(&names, &s.path);
    }
    if !confirmed {
        return review(&choices, &s.path);
    }
    let mut selected = Selection {
        app,
        installation,
        project: choices[0].0.clone(),
        ids: Default::default(),
        additional: Vec::new(),
    };
    for (name, id) in &choices {
        selected.ids.clear();
        selected.ids.insert(name.clone(), *id);
        selected.project.clone_from(name);
        let Ok(gh) = Github::installed(selected.clone()) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if let Err(error) = gh.inspect(Scenario::Check).await {
            let retry = format!(
                r#"<form method="post" action="{}/projects"><button>Change selection</button></form>"#,
                s.path
            );
            return match error.downcast_ref::<WorkflowIssue>() {
                Some(WorkflowIssue::Missing(branch)) => {
                    match starter(&selected.project, branch, &s.path, &choices) {
                        Ok(body) => page("Add a machine check", &format!("{body}{retry}")),
                        Err(_) => page("Check the project name", &retry),
                    }
                }
                Some(WorkflowIssue::Changed) => page(
                    "This check is different",
                    &format!(
                        "The existing machine check in {name} needs review. We left it unchanged. Ask the project owner to compare it with the starter file before continuing.{}{retry}",
                        preview()
                    ),
                ),
                None => page(
                    "Can’t verify this project",
                    &format!(
                        "Check your connection and the app’s access to {name}. Make sure the project has a default branch.{retry}"
                    ),
                ),
            };
        }
    }
    selected.ids = choices.iter().cloned().collect();
    let mut choices: Vec<_> = choices.into_iter().map(|(name, _)| name).collect();
    let summary = choices.join(", ");
    selected.project = choices.remove(0);
    selected.additional = choices;
    if crate::organizations::validate(&s.base, &s.root, &selected).is_err() {
        return page(
            "Review the connection",
            "This selection conflicts with an existing connection. Your current projects have not changed.",
        );
    }
    if tokio::time::Instant::now() >= s.expires
        || (s.adding && s.root.join("project.json").exists())
    {
        return page(
            "Setup closed",
            "Return to GitterUp and check your project list.",
        );
    }
    if s.write("project.json", &selected).is_err() {
        return page(
            "Couldn’t save your choice",
            "Check available storage and try again.",
        );
    }
    s.done.notify_one();
    if s.adding {
        return page(
            "Organization connected",
            "Return to GitterUp and choose a project. Automatic checks start off.",
        );
    }
    if s.desktop {
        return page(
            "Setup complete",
            "Return to GitterUp to finish setting up your Mac.",
        );
    }
    page(
        "Setup complete",
        &format!(
            "Connected {}. Close this tab and start the dashboard with gitterup serve.",
            summary
        ),
    )
}

/// Serve local onboarding for a personal account or organization for ten minutes.
/// Return startup, storage or networking errors. No browser is opened automatically.
pub(crate) async fn connect(root: PathBuf, org: Option<String>, desktop: bool) -> Result<()> {
    let (url, session) = begin(root, org, desktop, false).await?;
    let intro = if desktop {
        ""
    } else {
        "Open this private link on this computer within ten minutes\n"
    };
    println!("{intro}{url}");
    session.await
}

/// Bind a temporary setup server for the requested account. Return its local
/// link and the future that serves it. Fail on invalid registration or binding.
pub(crate) async fn begin(
    root: PathBuf,
    org: Option<String>,
    desktop: bool,
    adding: bool,
) -> Result<(
    String,
    impl std::future::Future<Output = Result<()>> + Send + 'static,
)> {
    let base = root;
    let root = crate::organizations::folder(&base, org.as_deref(), adding)?;
    ensure!(
        cfg!(target_os = "macos"),
        "Guided setup requires macOS Keychain"
    );
    ensure!(org.as_deref().is_none_or(safe), "Invalid organization");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let s = Setup {
        desktop,
        adding,
        base,
        host: listener.local_addr()?.to_string(),
        path: format!("/{}", Uuid::new_v4().simple()),
        state: Uuid::new_v4().simple().to_string(),
        root,
        org,
        used: Default::default(),
        expires: tokio::time::Instant::now() + Duration::from_secs(600),
        done: Default::default(),
    };
    if s.root.join("app.json").exists() {
        let app = s.registration()?;
        ensure!(
            s.org
                .as_ref()
                .is_none_or(|org| org.eq_ignore_ascii_case(&app.owner.login)),
            "This data folder is connected to another account"
        );
    }
    let url = format!("http://{}{}", s.host, s.path);
    let expires = s.expires;
    let done = s.done.clone();
    let router = Router::new()
        .route(&s.path, get(start))
        .route("/callback", get(callback))
        .route(&format!("{}/projects", s.path), post(projects))
        .route(&format!("{}/choose", s.path), post(choose))
        .layer(middleware::from_fn_with_state(s.clone(), protect))
        .with_state(s);
    Ok((url, async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                tokio::select! { _=tokio::time::sleep_until(expires)=>(), _=done.notified()=>() }
            })
            .await?;
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bulk_review_keeps_only_the_requested_projects() {
        use axum::extract::FromRequest;
        let names = vec![
            ("example/alpha".into(), 1),
            ("example/beta".into(), 2),
            ("example/new".into(), 3),
        ];
        let request = Request::builder()
            .method("POST")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(axum::body::Body::from("project=2&project=1"))
            .unwrap();
        let Form(mut fields) = Form::<Vec<(String, String)>>::from_request(request, &())
            .await
            .unwrap();
        let (choices, confirmed) = selection(&names, fields.clone()).unwrap();
        assert!(!confirmed);
        assert_eq!(choices, names[..2]);
        let response = review(&choices, "/setup");
        let bytes = axum::body::to_bytes(response.into_body(), 16000)
            .await
            .unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains("Projects selected <b>2</b>"));
        assert!(!html.contains("example/new"));
        fields.push(("confirm".into(), "yes".into()));
        assert_eq!(selection(&names, fields.clone()).unwrap(), (choices, true));
        assert_eq!(
            selection(&names[1..], fields.clone()).unwrap_err(),
            StatusCode::FORBIDDEN
        );
        fields.push(("project".into(), "2".into()));
        assert_eq!(
            selection(&names, fields).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }
    #[test]
    fn starter_preserves_exact_file_and_escapes_branch() {
        let preview = starter(
            "example/site",
            "feature/test&next",
            "/local",
            &[("example/site".into(), 41), ("example/other".into(), 42)],
        )
        .unwrap();
        let href = preview
            .split("href=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .replace("&amp;", "&");
        let url = reqwest::Url::parse(&href).unwrap();
        assert_eq!(url.host_str(), Some("github.com"));
        assert!(!href.contains("/local"));
        assert!(preview.contains(r#"value="41""#));
        assert!(preview.contains(r#"value="42""#));
        let fields = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(fields["value"], SOURCE);
        assert_eq!(fields["filename"], ".github/workflows/gitterup-check.yml");
        assert!(starter("example/project?query", "main", "/local", &[]).is_err());
    }
    fn setup() -> Setup {
        Setup {
            desktop: false,
            adding: false,
            base: PathBuf::new(),
            host: "127.0.0.1:45678".into(),
            path: "/setup".into(),
            root: std::env::temp_dir().join(Uuid::new_v4().to_string()),
            state: Uuid::new_v4().simple().to_string(),
            org: None,
            used: Default::default(),
            expires: tokio::time::Instant::now() + Duration::from_secs(600),
            done: Default::default(),
        }
    }
    #[test]
    fn one_conversion_only() {
        let s = setup();
        let mut c = Callback {
            state: "wrong".into(),
            code: "abc".into(),
        };
        assert!(!s.claim(&c));
        c.state = s.state.clone();
        c.code = "../".into();
        assert!(!s.claim(&c));
        c.code = "valid".into();
        assert!(s.claim(&c));
        assert!(!s.clone().claim(&c));
    }
    #[test]
    fn expired_callback_is_rejected() {
        let mut s = setup();
        s.expires = tokio::time::Instant::now();
        assert!(!s.claim(&Callback {
            state: s.state.clone(),
            code: "valid".into()
        }));
    }
    #[test]
    fn private_manifest_no_webhook_or_code_writes() {
        let manifest = setup().manifest();
        assert_eq!(manifest["public"], false);
        assert_eq!(manifest["hook_attributes"]["active"], false);
        assert_eq!(manifest["default_permissions"]["contents"], "read");
        assert_eq!(manifest["redirect_url"], "http://127.0.0.1:45678/callback");
    }
}
