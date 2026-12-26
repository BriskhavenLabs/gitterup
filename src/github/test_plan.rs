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
// regular directories with simple names can be suggested.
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

// The complete Git tree records each parent directory. Require real folders
// all the way down, and a regular manifest and lockfile in the same folder.
fn package_folders(files: &[Value]) -> Vec<&str> {
    use std::collections::HashMap;
    let by_path: HashMap<_, _> = files
        .iter()
        .filter_map(|file| Some((file["path"].as_str()?, file)))
        .collect();
    let mut folders = Vec::new();
    for (&path, &file) in &by_path {
        let Some(folder) = path.strip_suffix("/package.json") else {
            continue;
        };
        if !regular(file)
            || file["size"].as_u64().is_none_or(|n| n > 1024 * 1024)
            || !folder.split('/').all(folder_name)
        {
            continue;
        }
        let mut parent = folder;
        while by_path
            .get(parent)
            .is_some_and(|entry| entry["type"] == "tree")
        {
            let Some((next, _)) = parent.rsplit_once('/') else {
                if by_path
                    .get(format!("{folder}/package-lock.json").as_str())
                    .is_some_and(|lock| {
                        regular(lock) && lock["size"].as_u64().is_some_and(|n| n > 0)
                    })
                {
                    folders.push(folder);
                }
                break;
            };
            parent = next;
        }
    }
    folders.sort_by_cached_key(|name| (name.to_ascii_lowercase(), *name));
    folders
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
        self.preview_tests(revision, None, None).await
    }

    /// Inspect a verified revision. With a project and branch for an interactive
    /// preview, also suggest starter scripts for nested npm projects. Never mark
    /// a suggestion ready. Return an error on an incomplete GitHub read.
    pub(super) async fn preview_tests(
        &self,
        revision: &str,
        editor: Option<(&str, &str)>,
        selected: Option<&str>,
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
                return self
                    .folder_options(project, branch, revision, selected)
                    .await;
            }
            return Ok(missing(
                "No test instructions found. Ask the maintainer to add .gitterup/check.sh with the commands that test this project, or set up npm tests.",
            ));
        };
        self.npm_plan(&root, package, revision).await
    }

    /// Recheck a folder chosen in the interactive preview. Reject a changed
    /// default revision, workflow, inaccessible project or unlisted folder.
    /// Return setup guidance only. No repository files or checks are changed.
    pub(crate) async fn preview_folder(
        &self,
        project: &str,
        revision: &str,
        folder: &str,
    ) -> Result<Value> {
        let (branch, sha, _) = self.inspect(crate::Scenario::Project).await?;
        ensure!(
            revision == sha,
            "The project changed. Choose Check again to refresh the folder list."
        );
        self.preview_tests(&sha, Some((project, &branch)), Some(folder))
            .await
    }

    async fn folder_options(
        &self,
        project: &str,
        branch: &str,
        revision: &str,
        selected: Option<&str>,
    ) -> Result<Value> {
        // One recursive listing avoids a separate network request per directory.
        // Read only the selected manifest. Watch and queue checks skip discovery.
        let files = self.directory(&format!("{revision}?recursive=1")).await?;
        let folders = package_folders(&files);
        let mut advice = missing(
            "No test instructions found. Ask the maintainer to add .gitterup/check.sh with the commands that test this project, or set up npm tests.",
        );
        let folder = if let Some(name) = selected {
            folders
                .iter()
                .copied()
                .find(|&path| path == name)
                .context("Choose a folder from the current project list.")?
        } else if let Some(name) = folders.first() {
            *name
        } else {
            return Ok(advice);
        };
        let manifest_path = format!("{folder}/package.json");
        let raw = self
            .request(
                reqwest::Method::GET,
                &format!("/contents/{manifest_path}?ref={revision}"),
                None,
                true,
            )
            .await?;
        let plan = manifest(
            raw.as_str()
                .context("Could not read package.json. Check project access.")?,
        );
        if plan["state"] == "ready" {
            let source = folder_script(folder);
            let editor = super::file_editor(project, branch, ".gitterup/check.sh", &source)?;
            advice["options"] = json!([{"folder":folder,"source":source,"editor":editor}]);
        } else {
            advice = plan;
        }
        advice["folders"] = json!(folders);
        advice["selected"] = json!(folder);
        advice["revision"] = json!(revision);
        Ok(advice)
    }

    async fn npm_plan(&self, root: &[Value], package: &Value, revision: &str) -> Result<Value> {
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
                &format!("/contents/package.json?ref={revision}"),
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
    let mut entries = vec![
        json!({"path":"apps","type":"tree"}),
        json!({"path":"apps/site","type":"tree"}),
        json!({"path":"node_modules","type":"tree"}),
        json!({"path":"alias","type":"blob","mode":"120000"}),
    ];
    for name in [
        "web",
        "API",
        "apps/site/web",
        "no-tests",
        "docs",
        "other",
        "sample",
        "stuff",
        "tools",
        "zzz",
        "untrusted'",
        "node_modules/pkg",
        "missing/path",
        "alias/path",
        ".hidden",
        "bad-lock",
        "no-lock",
    ] {
        entries.push(json!({"path":name,"type":"tree"}));
        entries.push(
            json!({"path":format!("{name}/package.json"),"type":"blob","mode":"100644","size":33}),
        );
        if name != "no-lock" {
            let mode = if name == "bad-lock" {
                "120000"
            } else {
                "100644"
            };
            entries.push(json!({"path":format!("{name}/package-lock.json"),"type":"blob","mode":mode,"size":90}));
        }
    }
    let routes=Router::new()
        .route("/",get(||async {Json(json!({"private":true,"fork":false,"archived":false,"default_branch":"release/test","id":1}))}))
        .route("/commits/HEAD",get(||async {Json(json!({"sha":"tip"}))}))
        .route("/contents/.github/workflows/gitterup-project.yml",get(||async {include_str!("../../.github/workflows/gitterup-project.yml")}))
        .route("/git/trees/tip",get(move |uri:axum::http::Uri|{
            let tree=if uri.query()==Some("recursive=1"){entries.clone()}else{vec![json!({"path":"apps","type":"tree"})]};
            async move {Json(json!({"truncated":false,"tree":tree}))}
        }))
        .route("/contents/{*path}",get(move |uri:axum::http::Uri|{
            count.fetch_add(1,Ordering::SeqCst);
            async move {
            assert_eq!(uri.query(),Some("ref=tip"));
            match uri.path() {
                "/contents/apps/site/web/package.json"|"/contents/zzz/package.json"|"/contents/API/package.json"=>r#"{"scripts":{"test":"private command"}}"#,
                _=>"{}",
            }
        }}));
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    assert!(gh.require_tests("tip").await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let plan = gh.project_setup("example/site").await.unwrap();
    assert_eq!(plan["state"], "tests_missing");
    assert_eq!(
        plan["folders"],
        json!([
            "API",
            "apps/site/web",
            "docs",
            "no-tests",
            "other",
            "sample",
            "stuff",
            "tools",
            "web",
            "zzz"
        ])
    );
    assert_eq!(plan["selected"], "API");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let nested = gh
        .preview_folder("example/site", "tip", "apps/site/web")
        .await
        .unwrap();
    let last = gh
        .preview_folder("example/site", "tip", "zzz")
        .await
        .unwrap();
    for (preview, folder) in [(&plan, "API"), (&nested, "apps/site/web"), (&last, "zzz")] {
        assert!(!preview.to_string().contains("private command"));
        assert_eq!(preview["selected"], folder);
        assert_eq!(preview["options"].as_array().unwrap().len(), 1);
        let option = &preview["options"][0];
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
    let missing = gh
        .preview_folder("example/site", "tip", "no-tests")
        .await
        .unwrap();
    assert_eq!(missing["folders"], plan["folders"]);
    assert_eq!(missing["selected"], "no-tests");
    assert!(missing.get("options").is_none());
    for (revision, folder) in [("old", "API"), ("tip", "../web"), ("tip", "other-project")] {
        assert!(
            gh.preview_folder("example/site", revision, folder)
                .await
                .is_err()
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    server.abort();
}
