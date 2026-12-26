//! Temporary local setup pages. Only GitHub receives the registration form.
use crate::{
    Scenario,
    connection::{Registration, Selection, client, compose_storage, save_key},
    github::{Github, Issue, SOURCE, WORKFLOW, WorkflowIssue},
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
    // Hold the lock while reviewing a request. Once saved, reject late submissions.
    saved: Arc<tokio::sync::Mutex<bool>>,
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
<style>body{{overflow-wrap:anywhere;margin:9vh auto;padding:0 24px;max-width:520px;font:17px/1.55 system-ui;color:#25231f;background:#faf9f5}}strong{{color:#a6360b}}textarea{{width:100%;box-sizing:border-box;background:white;padding:12px;border-radius:10px}}summary{{cursor:pointer;font-weight:bold}}h1{{line-height:1.15}}button,a,select{{display:block;width:100%;box-sizing:border-box;border:1px solid #cbc4bd;border-radius:12px;padding:14px;margin:16px 0;font:inherit;color:inherit;cursor:pointer;text-align:center}}button,a{{background:#ff762f;border:0;font-weight:700;text-decoration:none}}a+form button,.secondary{{background:#e7e4df}}
button:disabled{{opacity:.55;cursor:default}}
ul,#projects{{max-height:32vh;overflow:auto;background:white;border-radius:12px;padding-block:6px}}
#projects label:not([hidden]){{display:block;padding:10px;cursor:pointer}}
#projects label:has(:checked){{background:#fff0de}}
#search{{width:100%;box-sizing:border-box;padding:10px;border:1px solid #978e83;border-radius:10px;font:inherit;margin:4px 0 10px}}
#summary{{display:block;margin:8px 0;font-weight:bold}}
</style>
<strong>GitterUp</strong><h1>{title}</h1>{body}</html>"#)).into_response()
}
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'self' https://github.com";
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
    h.entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(POLICY.parse().unwrap());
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
            "hook_attributes":{"url":"https://example.com","active":false},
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
    let storage = if compose_storage() {
        "The app key stays in a private Docker volume on this computer. The manager can only read it."
    } else {
        "The app key stays in this Mac’s Keychain."
    };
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
<p>{storage}</p><form action="https://github.com{prefix}/settings/apps/new?state={}" method="post"><input type="hidden" name="manifest" value='{manifest}'><button>Continue to GitHub ↗</button></form>"#,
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
            if compose_storage() {
                "Check GitHub for a newly created app. Remove the unused registration and check the setup service’s key volume before trying again."
            } else {
                "Check that your login Keychain is unlocked. GitterUp won’t replace an existing app key. If you already registered this app, reopen the original setup. Only remove a new GitHub registration if you’ve confirmed it’s unused."
            },
        );
    }
    Redirect::to(&s.path).into_response()
}
// Use only validated registration names and fixed messages here. Never include a
// raw response, private setup link or key in text intended for an account owner.
fn discovery_help(s: &Setup, app: &Registration, issue: Option<&Issue>) -> Response {
    let owner = &app.owner.login;
    let slug = &app.slug;
    let (title, advice) = match issue {
        Some(Issue::NotInstalled) => (
            "Finish installing your app",
            format!(
                r#"<p>GitHub hasn’t shown an installation for <b>{owner}</b> yet. If you haven’t installed the app, choose only the private projects you trust.</p>
<a href="https://github.com/apps/{slug}/installations/new" target="_blank" rel="noopener noreferrer">Install on GitHub ↗</a>
<p>Already requested approval? Ask an organization owner to check the request. Share only this message.</p>
<textarea aria-label="Message for the owner" rows="4" readonly>Please review the GitHub App installation request for {slug} on {owner} and confirm which private projects it can access.</textarea>"#
            ),
        ),
        Some(Issue::Suspended) => (
            "App access is paused",
            format!(
                "<p>GitHub has suspended <b>{slug}</b> on <b>{owner}</b>. Ask the account owner to check the installation and restore access. You don’t need to create another app.</p>"
            ),
        ),
        Some(issue @ Issue::SigningKey) => ("Check the saved app key", format!("<p>{issue}</p>")),
        Some(Issue::Authorization) => (
            "Check the app connection",
            format!(
                "<p>GitHub rejected the connection for <b>{slug}</b>. Check that the app still exists on <b>{owner}</b> and that the manager’s clock is correct.</p>"
            ),
        ),
        Some(issue) => ("Couldn’t load all projects", format!("<p>{issue}</p>")),
        None => (
            "No active private projects yet",
            format!(
                "<p>Check which projects <b>{owner}</b> shares with <b>{slug}</b>. Choose a private project that isn’t archived or a fork. Public projects stay hidden.</p>"
            ),
        ),
    };
    page(
        title,
        &format!(
            r#"{advice}<p>Your app registration is saved. If this page expires, reopen setup for the same account. No project changes were saved.</p>
<form method="post" action="{}/projects"><button>Check again</button></form>"#,
            s.path
        ),
    )
}

async fn discover(
    s: &Setup,
    app: &Registration,
) -> std::result::Result<(u64, Vec<(String, u64)>), Response> {
    match app.projects().await {
        Ok((_, names)) if names.is_empty() => Err(discovery_help(s, app, None)),
        Ok(list) => Ok(list),
        Err(error) => Err(discovery_help(
            s,
            app,
            Some(error.downcast_ref::<Issue>().unwrap_or(&Issue::App)),
        )),
    }
}

async fn projects(State(s): State<Setup>) -> Response {
    let Ok(app) = s.registration() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let (installation, names) = match tokio::time::timeout_at(s.expires, discover(&s, &app)).await {
        Ok(Ok(list)) => list,
        Ok(Err(help)) => return help,
        Err(_) => {
            return page(
                "Setup expired",
                "Reopen setup for the same account. Your app registration is saved.",
            );
        }
    };
    let saved = Selection::load(&s.root).ok();
    let choices = saved.as_ref().map_or_else(Vec::new, |saved| {
        previous_choices(saved, app.id, installation, &names)
    });
    picker(&names, &s.path, installation, &choices)
}

// A reused name or a new installation needs a fresh selection.
fn previous_choices(
    saved: &Selection,
    app_id: u64,
    installation: u64,
    names: &[(String, u64)],
) -> Projects {
    if saved.app.id != app_id || saved.installation != installation {
        return Vec::new();
    }
    let selected: std::collections::HashSet<_> = std::iter::once(&saved.project)
        .chain(&saved.additional)
        .collect();
    names
        .iter()
        .filter(|(name, id)| selected.contains(name) && saved.ids.get(name) == Some(id))
        .cloned()
        .collect()
}
fn picker(
    names: &[(String, u64)],
    path: &str,
    installation: u64,
    choices: &[(String, u64)],
) -> Response {
    let selected: std::collections::HashSet<_> = choices.iter().collect();
    let options: String = names
        .iter()
        .map(|project| {
            let (name, id) = project;
            let checked = if selected.contains(project) { " checked" } else { "" };
            format!(r#"<label><input type="checkbox" name="project" value="{installation}:{id}:{name}"{checked}> {name}</label>"#)
        })
        .collect();
    let count = names.len();
    let all = hidden(names, installation);
    scripted_page(
        "Choose projects",
        &format!(
            r#"<p>Choose from {count} private projects. Select only those you trust. We’ll check their setup without running any jobs.</p>
<div id="filters" hidden>
<label>Find a project<input id="search" type="search" autocomplete="off"></label>
<label><input id="selected-only" type="checkbox"> Show selected only</label>
<output id="summary" aria-live="polite"></output></div>
<form method="post" action="{path}/choose"><div id="projects">{options}</div><button id="review">Review selection</button></form>
<form id="all" method="post" action="{path}/choose">{all}<button class="secondary">Review all listed projects</button></form>"#
        ),
        include_str!("picker.js"),
    )
}

// Only allow the script bundled for this particular page.
fn scripted_page(title: &str, body: &str, script: &'static str) -> Response {
    let nonce = Uuid::new_v4().simple();
    let mut response = page(
        title,
        &format!(r#"{body}<script nonce="{nonce}">{script}</script>"#),
    );
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        format!("{POLICY}; script-src 'nonce-{nonce}'")
            .parse()
            .unwrap(),
    );
    response
}

fn confirmation_page(title: &str, body: &str) -> Response {
    scripted_page(
        title,
        &format!(r#"{body}<div role="status" id="checking"></div>"#),
        include_str!("confirm.js"),
    )
}

fn review(names: &[(String, u64)], path: &str, installation: u64) -> Response {
    let count = names.len();
    let list: String = names
        .iter()
        .map(|(n, id)| format!(r#"<li>{n}<input type="hidden" name="project" value="{installation}:{id}:{n}"></li>"#))
        .collect();
    confirmation_page(
        "Connect these projects?",
        &format!(
            r#"<p>Projects selected <b>{count}</b></p><p>GitterUp will check the latest code, runner list and starter file without starting a build. Anyone with access to this dashboard can run checks for these projects. This list replaces any previous selection for this account. New projects stay disconnected until you choose them.</p>
<form method="post" action="{path}/choose"><ul>{list}</ul><button name="confirm" value="yes">Connect</button>
<button class="secondary" formaction="{path}/edit">Change selection</button></form>"#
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
<textarea aria-label="Starter check" rows="12" readonly>{text}</textarea>
<button type="button" class="secondary" id="copy-check" hidden>Copy starter check</button>
<span id="copy-status" role="status"></span></details>
"#
    )
}

fn hidden(names: &[(String, u64)], installation: u64) -> String {
    names
        .iter()
        .map(|(n, id)| {
            format!(r#"<input type="hidden" name="project" value="{installation}:{id}:{n}">"#)
        })
        .collect()
}
// A project is eligible only after the exact workflow and its identity pass.
#[derive(Default)]
struct Readiness {
    ready: Projects,
    missing: Vec<(String, String)>,
    changed: Vec<(String, String, String)>,
    unavailable: Vec<(String, String)>,
}
impl Readiness {
    fn record(&mut self, choice: &(String, u64), result: Result<(String, String, u64)>) {
        let name = &choice.0;
        let fallback = "Check the project’s sharing settings and try again.";
        match result {
            Ok((_, _, id)) if id == choice.1 => self.ready.push(choice.clone()),
            Err(error) => match error.downcast_ref::<WorkflowIssue>() {
                Some(WorkflowIssue::Missing(branch)) => {
                    if let Ok(url) = crate::github::editor(name, branch, Scenario::Check) {
                        self.missing.push((name.clone(), url.replace('&', "&amp;")));
                    } else {
                        self.unavailable.push((name.clone(), fallback.into()));
                    }
                }
                Some(WorkflowIssue::Changed(diff)) => match diff.link(name, Scenario::Check) {
                    Ok(url) => self.changed.push((name.clone(), url, diff.message.clone())),
                    Err(_) => self.unavailable.push((name.clone(), fallback.into())),
                },
                None => self
                    .unavailable
                    .push((name.clone(), Issue::warning(&error, fallback))),
            },
            _ => self
                .unavailable
                .push((name.clone(), Issue::Identity.to_string())),
        }
    }

    fn report(&self, path: &str, installation: u64, choices: &[(String, u64)]) -> Response {
        let mut body =
            String::from("<p>Your selection is still pending. Nothing changed on GitHub.</p>");
        if !self.ready.is_empty() {
            let count = self.ready.len();
            let fields = hidden(&self.ready, installation);
            body.push_str(&format!("<h2>Ready ({count})</h2><ul>"));
            for (name, _) in &self.ready {
                body.push_str(&format!("<li>{name}</li>"));
            }
            body.push_str(&format!(r#"</ul><p>Anyone using this dashboard can run checks on these projects. Connecting only these replaces any previous selection for this account. Add the others later under Manage projects.</p>
<form method="post" action="{path}/choose">{fields}<button name="confirm" value="yes">Connect ready projects</button></form>"#));
        }
        if !self.missing.is_empty() {
            body.push_str("<h2>Add a machine check</h2><p>Review each file on GitHub and save it using your usual review process. If the editor opens empty, copy the starter check below. This check runs only when requested and does not read your code. If the file already exists, check access instead.</p>");
            for (name, url) in &self.missing {
                body.push_str(&format!(r#"<a target="_blank" rel="noopener noreferrer" href="{url}">Review {name} on GitHub ↗</a>"#));
            }
        }
        if !self.changed.is_empty() {
            body.push_str("<h2>Different check file</h2><p>Compare the checked revision with the starter below. Keep any custom steps you need. GitterUp leaves your file untouched.</p><ul>");
            for (name, url, message) in &self.changed {
                body.push_str(&format!(r#"<li>{message} <a target="_blank" rel="noopener noreferrer" href="{url}">View {name} on GitHub ↗</a></li>"#));
            }
            body.push_str("</ul>");
        }
        if !self.missing.is_empty() || !self.changed.is_empty() {
            body.push_str(&preview());
        }
        if !self.unavailable.is_empty() {
            body.push_str("<h2>Couldn’t verify access</h2><ul>");
            for (name, reason) in &self.unavailable {
                // Only validated project names and fixed, local explanations.
                body.push_str(&format!("<li><b>{name}</b><p>{reason}</p></li>"));
            }
            body.push_str("</ul>");
        }
        let fields = hidden(choices, installation);
        body.push_str(&format!(r#"<p>When all selected projects are ready, try again. Automatic checks stay off.</p>
<form method="post" action="{path}/choose">{fields}<button name="confirm" value="yes">Check again and connect all selected projects</button>
<button class="secondary" formaction="{path}/edit">Change selection</button></form>"#));
        confirmation_page("Review project setup", &body)
    }
}

type Projects = Vec<(String, u64)>;

// Bind consent to installation, project ID and displayed name. The
// order comes from discovery, including when the form fields arrive out of order.
fn selection(
    names: &[(String, u64)],
    installation: u64,
    fields: Vec<(String, String)>,
) -> Result<(Projects, bool), StatusCode> {
    let mut ids = std::collections::HashMap::new();
    let mut confirmed = false;
    for (key, value) in fields {
        match key.as_str() {
            "project" => {
                let mut parts = value.splitn(3, ':');
                let account = parts
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or(StatusCode::BAD_REQUEST)?;
                let id = parts
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or(StatusCode::BAD_REQUEST)?;
                let name = parts.next().ok_or(StatusCode::BAD_REQUEST)?;
                if account != installation {
                    return Err(StatusCode::FORBIDDEN);
                }
                if ids.insert(id, name.to_owned()).is_some() {
                    return Err(StatusCode::BAD_REQUEST);
                }
            }
            "confirm" if !confirmed && value == "yes" => confirmed = true,
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }
    let choices: Projects = names
        .iter()
        .filter(|(name, id)| ids.get(id) == Some(name))
        .cloned()
        .collect();
    if choices.len() != ids.len() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((choices, confirmed))
}

// Keep a small, fixed number of requests in flight. Dropping the set on
// cancellation aborts outstanding tasks. A finished subset is never saved.
const MAX_INSPECTIONS: usize = 3;

async fn inspect_projects(
    choices: &[(String, u64)],
    open: impl Fn(&str, u64) -> Result<Github>,
) -> Result<Readiness> {
    let mut pending = tokio::task::JoinSet::new();
    let mut results = Vec::with_capacity(choices.len());
    for (index, (name, id)) in choices.iter().enumerate() {
        if pending.len() == MAX_INSPECTIONS {
            results.push(pending.join_next().await.unwrap()?);
        }
        let id = *id;
        let gh = open(name, id)?;
        pending.spawn(async move { (index, gh.inspect_connection(id).await) });
    }
    while let Some(result) = pending.join_next().await {
        results.push(result?);
    }
    // Project discovery already sorted the names. Preserve that order even
    // when an earlier repository responds more slowly than its neighbors.
    results.sort_unstable_by_key(|(index, _)| *index);
    let mut checks = Readiness::default();
    for (index, result) in results {
        checks.record(&choices[index], result);
    }
    Ok(checks)
}

async fn choose(State(s): State<Setup>, Form(fields): Form<Vec<(String, String)>>) -> Response {
    process_selection(s, fields, false).await
}

async fn edit(State(s): State<Setup>, Form(fields): Form<Vec<(String, String)>>) -> Response {
    process_selection(s, fields, true).await
}

async fn process_selection(s: Setup, fields: Vec<(String, String)>, editing: bool) -> Response {
    let Ok(mut saved) = s.saved.try_lock() else {
        return page(
            "Already checking projects",
            "Wait for the first request to finish.",
        );
    };
    if *saved {
        return page("Setup complete", "Return to GitterUp to see your projects.");
    }
    let request = validate_selection(&s, fields, editing, &mut saved);
    match tokio::time::timeout_at(s.expires, request).await {
        Ok(response) => response,
        Err(_) => page(
            "Setup expired",
            "No changes were saved. Reopen setup and choose fewer projects at a time.",
        ),
    }
}

async fn validate_selection(
    s: &Setup,
    fields: Vec<(String, String)>,
    editing: bool,
    saved: &mut bool,
) -> Response {
    let Ok(app) = s.registration() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let (installation, names) = match discover(s, &app).await {
        Ok(list) => list,
        Err(help) => return help,
    };
    let (choices, confirmed) = match selection(&names, installation, fields) {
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
    if editing || choices.is_empty() {
        return picker(&names, &s.path, installation, &choices);
    }
    if !confirmed {
        return review(&choices, &s.path, installation);
    }
    let checks = inspect_projects(&choices, |name, id| {
        Github::installed(Selection {
            app: app.clone(),
            installation,
            project: name.to_owned(),
            ids: [(name.to_owned(), id)].into(),
            additional: Vec::new(),
        })
    })
    .await;
    let Ok(checks) = checks else {
        return page(
            "Couldn’t check projects",
            "No changes were saved. Return to setup and try again.",
        );
    };
    if checks.ready.len() != choices.len() {
        return checks.report(&s.path, installation, &choices);
    }
    let ids = choices.iter().cloned().collect();
    let mut choices: Vec<_> = choices.into_iter().map(|(name, _)| name).collect();
    let summary = choices.join(", ");
    let selected = Selection {
        app,
        installation,
        ids,
        project: choices.remove(0),
        additional: choices,
    };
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
    *saved = true;
    s.done.notify_one();
    if s.adding {
        return page(
            "Organization connected",
            "Return to GitterUp and choose a project. Automatic checks start off.",
        );
    }
    if compose_storage() {
        return page(
            "Setup complete",
            "Close this tab and return to the terminal for your private dashboard link.",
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

/// Silently read GitHub organizations accessible to the local `gh` CLI, if
/// installed and signed in. Return sorted, deduplicated organization logins or
/// an empty list on any error or timeout. Never prompts or fails.
pub(crate) async fn local_gh_orgs() -> Vec<String> {
    let command = tokio::process::Command::new("gh")
        .args(["api", "user/orgs", "--paginate", "--jq", ".[].login"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(4), command).await else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut orgs: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| crate::organizations::valid(name))
        .map(str::to_owned)
        .collect();
    orgs.sort_by_key(|name| name.to_ascii_lowercase());
    orgs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    orgs
}

/// Verify whether a GitHub organization exists before opening a browser.
/// Returns `Ok(false)` when GitHub responds with `404 Not Found`, and `Ok(true)`
/// on `200 OK` or transient/rate-limit responses so offline setups are not blocked.
/// Fails on invalid organization names.
pub(crate) async fn check_github_org(org: &str) -> Result<bool> {
    ensure!(
        crate::organizations::valid(org),
        "Enter just the GitHub organization name."
    );
    let Ok(http) = client() else {
        return Ok(true);
    };
    let request = http
        .get(format!("https://api.github.com/orgs/{org}"))
        .timeout(Duration::from_secs(5))
        .send();
    match request.await {
        Ok(res) if res.status() == reqwest::StatusCode::NOT_FOUND => Ok(false),
        _ => Ok(true),
    }
}

/// Serve onboarding for an account under root for ten minutes. Desktop mode
/// prints only the link. Adding mode permits only a new organization.
/// Return startup, storage or networking errors. No browser is opened automatically.
pub(crate) async fn connect(
    root: PathBuf,
    org: Option<String>,
    desktop: bool,
    adding: bool,
) -> Result<()> {
    let _writer = crate::organizations::writer(&root)?;
    ensure!(!adding || org.is_some(), "Choose a new organization.");
    let (url, session) = begin(root, org, desktop, adding).await?;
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
        cfg!(target_os = "macos") || compose_storage(),
        "Use the Mac app or the Compose setup service"
    );
    ensure!(org.as_deref().is_none_or(safe), "Invalid organization");
    // Compose publishes only the host loopback port. The callback URL, Host
    // and Origin checks must still refer to the address used by the browser.
    let bind = if compose_storage() {
        "0.0.0.0:5785"
    } else {
        "127.0.0.1:0"
    };
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let s = Setup {
        desktop,
        adding,
        base,
        host: format!("127.0.0.1:{}", listener.local_addr()?.port()),
        path: format!("/{}", Uuid::new_v4().simple()),
        state: Uuid::new_v4().simple().to_string(),
        root,
        org,
        used: Default::default(),
        saved: Default::default(),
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
    let saved = s.saved.clone();
    let router = Router::new()
        .route(&s.path, get(start))
        .route("/callback", get(callback))
        .route(&format!("{}/projects", s.path), post(projects))
        .route(&format!("{}/choose", s.path), post(choose))
        .route(&format!("{}/edit", s.path), post(edit))
        .layer(middleware::from_fn_with_state(s.clone(), protect))
        .with_state(s);
    Ok((url, async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                tokio::select! { _=tokio::time::sleep_until(expires)=>(), _=done.notified()=>() }
            })
            .await?;
        ensure!(
            !compose_storage() || *saved.lock().await,
            "Setup expired. Reopen setup and review your projects."
        );
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn large_selection_bounds_requests_and_keeps_discovery_order() {
        use axum::http::{HeaderMap, Uri};
        use std::sync::atomic::AtomicUsize;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let high = peak.clone();
        let first = Arc::new(tokio::sync::Barrier::new(MAX_INSPECTIONS));
        let routes = Router::new().fallback(get(move |uri: Uri, headers: HeaderMap| {
            let (active, peak, first) = (active.clone(), high.clone(), first.clone());
            async move {
                // A different fake credential identifies each project's reads.
                let id: u64 = headers["authorization"]
                    .to_str()
                    .unwrap()
                    .strip_prefix("Bearer example-")
                    .unwrap()
                    .parse()
                    .unwrap();
                if uri.path() == "/" {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    if id <= MAX_INSPECTIONS as u64 {
                        first.wait().await;
                    }
                    if id == 1 {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                    return axum::Json(json!({
                        "id": if id == 499 {999} else {id},
                        "private":true,"archived":false,"fork":false,"default_branch":"main"
                    }))
                    .into_response();
                }
                assert_ne!(
                    id, 499,
                    "Identity mismatch must stop before any further read"
                );
                if uri.path() == "/actions/runners" {
                    assert_eq!(uri.query(), Some("per_page=1&page=1"));
                    return match id {
                        9 => StatusCode::FORBIDDEN.into_response(),
                        10 => StatusCode::TOO_MANY_REQUESTS.into_response(),
                        11 => axum::Json(json!({"runners":"invalid"})).into_response(),
                        _ => axum::Json(json!({"runners":[]})).into_response(),
                    };
                }
                if uri.path() == "/commits/HEAD" {
                    if id == 12 {
                        return StatusCode::CONFLICT.into_response();
                    }
                    return axum::Json(json!({"sha":format!("revision-{id}")})).into_response();
                }
                assert_eq!(uri.query().unwrap(), format!("ref=revision-{id}"));
                match id {
                    3 => StatusCode::NOT_FOUND.into_response(),
                    5 => "changed".into_response(),
                    8 => StatusCode::FORBIDDEN.into_response(),
                    _ => SOURCE.into_response(),
                }
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let choices: Projects = (1..=500)
            .map(|i| (format!("example/project-{i:03}"), i))
            .collect();
        let checks = inspect_projects(&choices, |name, id| {
            let mut client = Github::new(name, format!("example-{id}"))?;
            client.use_test_server(port);
            Ok(client)
        });
        let report = tokio::time::timeout(Duration::from_secs(20), checks)
            .await
            .unwrap()
            .unwrap();
        server.abort();
        assert_eq!(peak.load(Ordering::SeqCst), 3);
        assert!(report.missing.is_empty());
        assert!(report.changed.is_empty());
        assert_eq!(
            report.unavailable,
            [9, 10, 11, 12, 499]
                .into_iter()
                .zip([
                    Issue::RunnerPermission,
                    Issue::Limit,
                    Issue::RunnerList,
                    Issue::Revision,
                    Issue::Identity
                ])
                .map(|(id, issue)| (format!("example/project-{id:03}"), issue.to_string()))
                .collect::<Vec<_>>()
        );
        let expected: Projects = choices
            .into_iter()
            .filter(|(_, id)| !matches!(id, 9..=12 | 499))
            .collect();
        assert_eq!(report.ready, expected);
    }

    #[tokio::test]
    async fn expired_batch_does_not_start_waiting_projects() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let choices: Projects = (1..=10)
            .map(|i| (format!("example/project-{i}"), i))
            .collect();
        let opened = std::cell::Cell::new(0);
        // Leave the listener silent. Only the first three clients may start.
        let checks = inspect_projects(&choices, |name, _| {
            opened.set(opened.get() + 1);
            let mut client = Github::new(name, "example".into())?;
            client.use_test_server(port);
            Ok(client)
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(100), checks)
                .await
                .is_err()
        );
        assert_eq!(opened.get(), MAX_INSPECTIONS);
    }

    #[tokio::test]
    async fn concurrent_and_late_submissions_cannot_replace_a_selection() {
        let s = setup();
        let mut saving = s.saved.lock().await;
        let duplicate = process_selection(s.clone(), vec![], false).await;
        let html = axum::body::to_bytes(duplicate.into_body(), 16000)
            .await
            .unwrap();
        assert!(
            std::str::from_utf8(&html)
                .unwrap()
                .contains("Already checking projects")
        );
        *saving = true;
        drop(saving);
        let late = process_selection(s.clone(), vec![], false).await;
        let html = axum::body::to_bytes(late.into_body(), 16000).await.unwrap();
        assert!(
            std::str::from_utf8(&html)
                .unwrap()
                .contains("Setup complete")
        );
        assert!(!s.root.join("project.json").exists());
    }

    #[test]
    fn restore_only_unchanged_projects_from_the_same_connection() {
        let saved: Selection = serde_json::from_value(json!({
            "app":{"id":42,"slug":"example","owner":{"login":"example"}},
            "installation":7, "project":"example/site", "additional":["example/docs","example/old"],
            "ids":{"example/site":1,"example/docs":2,"example/old":3,"example/unused":4}
        }))
        .unwrap();
        let names = vec![
            ("example/site".into(), 1),
            ("example/docs".into(), 22),
            ("example/renamed".into(), 3),
            ("example/unused".into(), 4),
            ("example/new".into(), 5),
        ];
        assert_eq!(previous_choices(&saved, 42, 7, &names), names[..1]);
        assert!(previous_choices(&saved, 43, 7, &names).is_empty());
        assert!(previous_choices(&saved, 42, 8, &names).is_empty());
    }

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
            .body(axum::body::Body::from(
                "project=7:2:example/beta&project=7:1:example/alpha",
            ))
            .unwrap();
        let Form(mut fields) = Form::<Vec<(String, String)>>::from_request(request, &())
            .await
            .unwrap();
        let (choices, confirmed) = selection(&names, 7, fields.clone()).unwrap();
        assert!(!confirmed);
        assert_eq!(choices, names[..2]);
        let response = review(&choices, "/setup", 7);
        let bytes = axum::body::to_bytes(response.into_body(), 16000)
            .await
            .unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains("Projects selected <b>2</b>"));
        assert!(!html.contains("example/new"));
        fields.push(("confirm".into(), "yes".into()));
        assert_eq!(
            selection(&names, 7, fields.clone()).unwrap(),
            (choices, true)
        );
        assert_eq!(
            selection(&names[1..], 7, fields.clone()).unwrap_err(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            selection(&names, 8, fields.clone()).unwrap_err(),
            StatusCode::FORBIDDEN
        );
        let mut renamed = names.clone();
        renamed[0].0 = "example/renamed".into();
        assert_eq!(
            selection(&renamed, 7, fields.clone()).unwrap_err(),
            StatusCode::FORBIDDEN
        );
        fields.push(("project".into(), "7:2:example/beta".into()));
        assert_eq!(
            selection(&names, 7, fields).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }
    #[tokio::test]
    async fn mixed_projects_offer_only_verified_names_and_preserve_the_starter() {
        let names: Projects = vec![
            ("example/site".into(), 41),
            ("example/other".into(), 42),
            ("example/different".into(), 43),
            ("example/blocked".into(), 44),
            ("example/moved".into(), 45),
        ];
        let mut report = Readiness::default();
        report.record(
            &names[0],
            Err(WorkflowIssue::Missing("feature/test&next".into()).into()),
        );
        report.record(&names[1], Ok(("main".into(), "commit".into(), 42)));
        report.record(
            &names[2],
            Err(WorkflowIssue::Changed(crate::github::Difference::describe(
                "abc123".into(),
                "first\nprivate text",
                "first\nnext\n",
            ))
            .into()),
        );
        report.record(
            &names[3],
            Err(anyhow::anyhow!("private error").context(Issue::RunnerPermission)),
        );
        report.record(&names[4], Ok(("main".into(), "commit".into(), 99)));
        let failed = Readiness {
            unavailable: vec![("example/site".into(), Issue::RunnerPermission.to_string())],
            ..Default::default()
        };
        let empty =
            axum::body::to_bytes(failed.report("/local", 7, &names[..1]).into_body(), 32000)
                .await
                .unwrap();
        assert!(
            !std::str::from_utf8(&empty)
                .unwrap()
                .contains("Connect ready projects")
        );
        let page = report.report("/local", 7, &names);
        let bytes = axum::body::to_bytes(page.into_body(), 32000).await.unwrap();
        let preview = std::str::from_utf8(&bytes).unwrap();
        // The browser test requests the same HTML used by this test. Never
        // serve a test route or include these fictional projects in a build.
        if let Some(folder) = std::env::var_os("GITTERUP_TEST_PAGES") {
            use std::io::Write;
            let catalog: Projects = (1..=500)
                .map(|i| (format!("example/project-{i:03}"), i))
                .collect();
            let pair = [catalog[0].clone(), catalog[499].clone()];
            for (name, response) in [
                ("large", picker(&catalog, "/local", 7, &[])),
                ("edited", picker(&catalog, "/local", 7, &pair)),
                ("pair", review(&pair, "/local", 7)),
                ("choose", picker(&names, "/local", 7, &[])),
                ("review", review(&names, "/local", 7)),
                ("report", report.report("/local", 7, &names)),
            ] {
                if let Some(policy) = response
                    .headers()
                    .get(axum::http::header::CONTENT_SECURITY_POLICY)
                {
                    std::fs::write(
                        PathBuf::from(&folder).join(format!("{name}.policy")),
                        policy.as_bytes(),
                    )
                    .unwrap();
                }
                let bytes = axum::body::to_bytes(response.into_body(), 512000)
                    .await
                    .unwrap();
                std::fs::File::create_new(PathBuf::from(&folder).join(name))
                    .unwrap()
                    .write_all(&bytes)
                    .unwrap();
            }
        }
        let mut forms = preview
            .split("<form ")
            .skip(1)
            .map(|f| f.split("</form>").next().unwrap());
        let ready = forms.next().unwrap();
        assert!(ready.contains("7:42:example/other"));
        assert_eq!(ready.matches("name=\"project\"").count(), 1);
        assert!(ready.contains("Connect ready projects"));
        assert_eq!(forms.next().unwrap().matches("name=\"project\"").count(), 5);
        assert_eq!(preview.matches("href=").count(), 2);
        assert!(
            preview
                .contains("/example/different/blob/abc123/.github/workflows/gitterup-check.yml#L2")
        );
        assert!(!preview.contains("private text"));
        assert!(!preview.contains("private error"));
        assert!(preview.contains("Different check file"));
        assert!(preview.contains("Couldn’t verify access"));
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

        let fields = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(fields["value"], SOURCE);
        assert_eq!(fields["filename"], ".github/workflows/gitterup-check.yml");
        assert!(crate::github::editor("example/project?query", "main", Scenario::Check).is_err());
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
            saved: Default::default(),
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
