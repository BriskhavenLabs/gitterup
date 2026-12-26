//! Preview the same test choices as the project workflow at one immutable revision.
//! Never return manifest contents or project-supplied commands to the dashboard.
use super::{Github, Value, json};
use anyhow::{Context, Result, ensure};

fn missing(message: &str) -> Value {
    json!({"state":"tests_missing","message":message})
}

fn regular(file: &Value) -> bool {
    file["type"] == "blob" && matches!(file["mode"].as_str(), Some("100644" | "100755"))
}

fn entry<'a>(tree: &'a [Value], name: &str) -> Option<&'a Value> {
    tree.iter().find(|file| file["path"] == name)
}

fn manifest(text: &str) -> Value {
    let Ok(package) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
        return missing(
            "The project’s package.json is not valid JSON. Ask the project maintainer to correct it.",
        );
    };
    if package["scripts"]["test"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return missing(
            "The project has no npm test command. Ask the maintainer to add a test command to scripts.test in package.json.",
        );
    }
    json!({"state":"ready","plan":"npm"})
}

// Restrict paths used in both a shell script and a GitHub request. Only
// immediate, regular directories with simple names can be suggested.
fn folder_name(value: &str) -> bool {
    value.len() <= 80
        && value != "node_modules"
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn folder_script(folder: &str) -> String {
    include_str!("npm-folder.sh").replace("__FOLDER__", folder)
}

impl Github {
    /// Verify that the exact project revision has usable test instructions.
    /// Return success or a fixed setup message, never remote content or credentials.
    pub(crate) async fn require_tests(&self, revision: &str) -> Result<()> {
        let plan = self.test_plan(revision).await.map_err(|error| {
            anyhow::anyhow!("{}", super::Issue::warning(&error,
                "Could not verify the test instructions. Check project access and choose Project code to review the setup."))
        })?;
        ensure!(
            plan["state"] == "ready" && matches!(plan["plan"].as_str(), Some("script" | "npm")),
            "{}",
            plan["message"]
                .as_str()
                .unwrap_or("Review the project test instructions.")
        );
        Ok(())
    }

    async fn directory(&self, revision: &str) -> Result<Vec<Value>> {
        let mut tree = self.get(&format!("/git/trees/{revision}")).await?;
        ensure!(
            tree["truncated"] == false,
            "GitHub did not return the complete file list. Check the project on GitHub."
        );
        serde_json::from_value(tree["tree"].take()).context("Could not read the project file list")
    }

    /// Check test prerequisites for the verified commit. Return a fixed preview
    /// or setup guidance. Propagate access errors and incomplete directory reads.
    pub(super) async fn test_plan(&self, revision: &str) -> Result<Value> {
        self.preview_tests(revision, None).await
    }

    /// Inspect a verified revision. With a project and branch for an interactive
    /// preview, also suggest starter scripts for nested npm projects. Never mark
    /// a suggestion ready. Return an error on an incomplete GitHub read.
    pub(super) async fn preview_tests(
        &self,
        revision: &str,
        editor: Option<(&str, &str)>,
    ) -> Result<Value> {
        let root = self.directory(revision).await?;
        if let Some(folder) = entry(&root, ".gitterup") {
            if folder["mode"] == "120000" {
                return Ok(missing(
                    "The .gitterup folder is a shortcut. Ask the maintainer to use a regular folder for the test script.",
                ));
            }
            if folder["type"] == "tree" {
                let id = folder["sha"]
                    .as_str()
                    .filter(|id| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                    .context("Invalid project folder ID")?;
                let files = self.directory(id).await?;
                if let Some(file) = entry(&files, "check.sh") {
                    if !regular(file) || file["size"].as_u64().unwrap_or(0) == 0 {
                        return Ok(missing(
                            "Ask the maintainer to save .gitterup/check.sh as a regular file containing the project’s test commands. This file takes priority over npm tests.",
                        ));
                    }
                    return Ok(json!({"state":"ready","plan":"script"}));
                }
            }
        }
        let Some(package) = entry(&root, "package.json") else {
            if let Some((project, branch)) = editor
                && entry(&root, ".gitterup").is_none_or(|e| e["type"] == "tree")
            {
                return self.folder_options(project, branch, revision, &root).await;
            }
            return Ok(missing(
                "No test instructions found. Ask the maintainer to add .gitterup/check.sh with the commands that test this project, or set up npm tests.",
            ));
        };
        self.npm_plan(&root, package, "", revision).await
    }

    async fn folder_options(
        &self,
        project: &str,
        branch: &str,
        revision: &str,
        root: &[Value],
    ) -> Result<Value> {
        let mut folders: Vec<_> = root
            .iter()
            .filter_map(|folder| {
                let name = folder["path"].as_str()?;
                (folder["type"] == "tree" && folder_name(name)).then_some((name, folder))
            })
            .collect();
        folders.sort_by_key(|(name, _)| name.to_ascii_lowercase());
        let mut options = Vec::new();
        // Bound extra GitHub reads. Automatic checks never take this path.
        let limited = folders.len() > 8;
        for (name, folder) in folders.into_iter().take(8) {
            let id = folder["sha"]
                .as_str()
                .filter(|id| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .context("Invalid test folder ID")?;
            let files = self.directory(id).await?;
            let Some(package) = entry(&files, "package.json") else {
                continue;
            };
            let plan = self
                .npm_plan(&files, package, &format!("{name}/"), revision)
                .await?;
            if plan["state"] == "ready" {
                let source = folder_script(name);
                let editor = super::file_editor(project, branch, ".gitterup/check.sh", &source)?;
                options.push(json!({"folder":name,"source":source,"editor":editor}));
            }
        }
        let mut advice = missing(
            "No test instructions found. Ask the maintainer to add .gitterup/check.sh with the commands that test this project, or set up npm tests.",
        );
        advice["options"] = json!(options);
        advice["limited"] = json!(limited);
        Ok(advice)
    }

    async fn npm_plan(
        &self,
        root: &[Value],
        package: &Value,
        prefix: &str,
        revision: &str,
    ) -> Result<Value> {
        if !regular(package) || package["size"].as_u64().is_none_or(|n| n > 1024 * 1024) {
            return Ok(missing(
                "GitterUp can preview a regular package.json up to 1 MiB. Ask the maintainer to review this file or provide .gitterup/check.sh.",
            ));
        }
        if !entry(root, "package-lock.json")
            .is_some_and(|lock| regular(lock) && lock["size"].as_u64().is_some_and(|n| n > 0))
        {
            return Ok(missing(
                "The npm dependency list is missing or empty. Ask the maintainer to save package-lock.json next to package.json so the test computer can install the right versions.",
            ));
        }
        let raw = self
            .request(
                reqwest::Method::GET,
                &format!("/contents/{prefix}package.json?ref={revision}"),
                None,
                true,
            )
            .await?;
        Ok(manifest(raw.as_str().context(
            "Could not read package.json. Check project access.",
        )?))
    }
}

#[test]
fn npm_needs_a_test_command_and_never_exposes_it() {
    for value in [
        "{",
        "{}",
        r#"{"scripts":{"test":" "}}"#,
        r#"{"scripts":{"test":true}}"#,
    ] {
        assert_eq!(manifest(value)["state"], "tests_missing");
    }
    assert_eq!(
        manifest(r#"{"scripts":{"test":"private command"}}"#),
        json!({"state":"ready","plan":"npm"})
    );
}

#[tokio::test]
async fn missing_files_and_partial_lists_do_not_claim_readiness() {
    use axum::{Json, Router, routing::get};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut gh = Github::new("example/site", "unused".into()).unwrap();
    gh.use_test_server(listener.local_addr().unwrap().port());
    let package = json!({"path":"package.json","type":"blob","mode":"100644","size":37});
    let folder = json!({"path":".gitterup","type":"tree","sha":"a".repeat(40)});
    let mut routes = Router::new();
    for (path, tree) in [
        ("empty", json!([])),
        ("npm", json!([package])),
        ("partial", json!([])),
        (
            "custom",
            json!([folder,package,{"path":"package-lock.json","type":"blob","mode":"100644","size":20}]),
        ),
        (
            &*"a".repeat(40),
            json!([{"path":"check.sh","type":"blob","mode":"100755","size":0}]),
        ),
    ] {
        let truncated = path == "partial";
        routes = routes.route(
            &format!("/git/trees/{path}"),
            get(move || async move { Json(json!({"tree":tree,"truncated":truncated})) }),
        );
    }
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    for (path, reason) in [
        ("empty", "No test instructions"),
        ("npm", "package-lock.json"),
        ("custom", "check.sh"),
    ] {
        let advice = gh.test_plan(path).await.unwrap();
        assert_eq!(advice["state"], "tests_missing");
        assert!(advice["message"].as_str().unwrap().contains(reason));
    }
    assert!(gh.test_plan("partial").await.is_err());
    assert!(gh.test_plan("unavailable").await.is_err());
    server.abort();
}

#[tokio::test]
async fn review_nested_projects_without_claiming_readiness_or_exposing_commands() {
    use axum::{Json, Router, routing::get};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut gh = Github::new("example/site", "unused".into()).unwrap();
    gh.use_test_server(listener.local_addr().unwrap().port());
    for invalid in [
        "..",
        ".git",
        "-flags",
        "app/sub",
        "app'",
        "app$",
        "app;echo",
        "node_modules",
        "work\n",
    ] {
        assert!(!folder_name(invalid));
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let id = "a".repeat(40);
    let names = [
        "web",
        "API",
        "no-tests",
        "docs",
        "other",
        "sample",
        "stuff",
        "tools",
        "zzz",
        "untrusted'",
    ];
    let mut entries = names
        .map(|name| json!({"path":name,"type":"tree","sha":id}))
        .to_vec();
    entries.push(json!({"path":"alias","type":"blob","mode":"120000"}));
    let routes=Router::new()
        .route("/",get(||async {Json(json!({"private":true,"fork":false,"archived":false,"default_branch":"release/test","id":1}))}))
        .route("/commits/HEAD",get(||async {Json(json!({"sha":"tip"}))}))
        .route("/contents/.github/workflows/gitterup-project.yml",get(||async {include_str!("../../.github/workflows/gitterup-project.yml")}))
        .route("/git/trees/tip",get(move ||{
            let tree=entries.clone();
            async move {Json(json!({"truncated":false,"tree":tree}))}
        }))
        .route(&format!("/git/trees/{id}"),get(move ||{
            count.fetch_add(1,Ordering::SeqCst);
            async {Json(json!({"truncated":false,"tree":[
                {"path":"package.json","mode":"100644","type":"blob","size":35},
                {"path":"package-lock.json","mode":"100644","type":"blob","size":70}
            ]}))}
        }))
        .route("/contents/{folder}/package.json",get(|uri:axum::http::Uri|async move{
            assert_eq!(uri.query(),Some("ref=tip"));
            match uri.path() {
                "/contents/web/package.json"|"/contents/API/package.json"=>r#"{"scripts":{"test":"private command"}}"#,
                _=>"{}",
            }
        }));
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    assert!(gh.require_tests("tip").await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let plan = gh.project_setup("example/site").await.unwrap();
    assert_eq!(plan["state"], "tests_missing");
    assert_eq!(plan["limited"], true);
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert!(!plan.to_string().contains("private command"));
    let options = plan["options"].as_array().unwrap();
    assert_eq!(options.len(), 2);
    for (option, folder) in options.iter().zip(["API", "web"]) {
        assert_eq!(option["folder"], folder);
        assert_eq!(option["source"], folder_script(folder));
        let url = reqwest::Url::parse(option["editor"].as_str().unwrap()).unwrap();
        assert_eq!(url.path(), "/example/site/new/release%2Ftest");
        let query = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(query["filename"], ".gitterup/check.sh");
        assert_eq!(query["value"], option["source"].as_str().unwrap());
    }
    server.abort();
}
