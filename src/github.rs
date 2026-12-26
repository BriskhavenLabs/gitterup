//! The manager owns GitHub credentials. Only a single-use registration goes to a guest.
pub(crate) mod inventory;
mod issue;
mod migration;
mod test_plan;
pub(crate) use issue::Issue;
pub(crate) mod queue;
use crate::{Job, Scenario};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

pub(crate) const WORKFLOW: &str = "gitterup-check.yml";
pub(crate) const SOURCE: &str = include_str!("../.github/workflows/gitterup-check.yml");

#[derive(Debug)]
pub(crate) enum WorkflowIssue {
    Missing(String),
    Changed(Difference),
}
impl std::fmt::Display for WorkflowIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing(_) => "GitHub could not find the check file on the default branch.",
            Self::Changed(_) => "The check has changed. Review it before running.",
        })
    }
}
impl std::error::Error for WorkflowIssue {}

// Keep only the location and a plain explanation. A private workflow may
// contain sensitive text, even on a line that looks like a comment.
#[derive(Debug, Clone)]
pub(crate) struct Difference {
    revision: String,
    line: usize,
    pub(crate) message: String,
}

impl Difference {
    /// Compare two unequal files at the given revision. Return the first
    /// difference without retaining either file. No reads or errors.
    pub(crate) fn describe(revision: String, actual: &str, expected: &str) -> Self {
        let line = actual
            .bytes()
            .zip(expected.bytes())
            .take_while(|(a, b)| a == b)
            .filter(|(a, _)| *a == b'\n')
            .count()
            + 1;
        let message = if actual.replace("\r\n", "\n") == expected {
            "Only the line endings differ. Save the file with Unix (LF) line endings.".into()
        } else if actual.trim_end_matches('\n') == expected.trim_end_matches('\n') {
            "Only the final line break differs. End the file with exactly one newline.".into()
        } else if actual.is_empty() {
            "The existing file is empty.".into()
        } else if expected.starts_with(actual) {
            format!("The file ends early. Compare the starter from line {line}.")
        } else {
            format!("The first difference is on line {line}.")
        };
        Self {
            revision,
            line: line.min(actual.lines().count().max(1)),
            message,
        }
    }

    /// Build a read-only link for this exact revision and check type.
    /// Reject invalid project names and revisions before embedding the link.
    pub(crate) fn link(&self, project: &str, scenario: Scenario) -> Result<String> {
        ensure!(
            valid_repo(project)
                && !self.revision.is_empty()
                && self
                    .revision
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid workflow location"
        );
        let (file, _) = workflow(scenario);
        Ok(format!(
            "https://github.com/{project}/blob/{}/.github/workflows/{file}#L{}",
            self.revision, self.line
        ))
    }
}

// Keep the previous dual-architecture project check executable during
// upgrades. Only these exact bytes are accepted in addition to the new file.
const COMBINED_PROJECT: &str = include_str!("github/legacy/combined-project.yml");

fn supported(scenario: Scenario, source: &str) -> bool {
    source == workflow(scenario).1 || (scenario == Scenario::Project && source == COMBINED_PROJECT)
}

fn workflow(scenario: Scenario) -> (&'static str, &'static str) {
    match scenario {
        Scenario::Project => (
            "gitterup-project.yml",
            include_str!("../.github/workflows/gitterup-project.yml"),
        ),
        _ => (WORKFLOW, SOURCE),
    }
}

#[derive(Clone)]
pub(crate) struct Github {
    client: Client,
    token: String,
    access: Option<crate::connection::Access>,
    base: String,
    // Clones for this project share the last explicit check for this manager session.
    verification: std::sync::Arc<tokio::sync::Mutex<()>>,
    access_warning: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

/// Check whether a string has a safe owner and repository path.
pub(crate) fn valid_repo(repo: &str) -> bool {
    let parts: Vec<_> = repo.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|s| {
            !s.is_empty()
                && ![".", ".."].contains(s)
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
}

/// Return a GitHub editor URL for the exact starter file, without saving anything.
/// Reject invalid projects and propagate URL parsing errors.
pub(crate) fn editor(project: &str, branch: &str, scenario: Scenario) -> Result<String> {
    let (file, source) = workflow(scenario);
    file_editor(
        project,
        branch,
        &format!(".github/workflows/{file}"),
        source,
    )
}

fn file_editor(project: &str, branch: &str, file: &str, source: &str) -> Result<String> {
    ensure!(valid_repo(project), "Invalid project");
    let mut url = reqwest::Url::parse(&format!("https://github.com/{project}/new/"))?;
    url.path_segments_mut().unwrap().pop_if_empty().push(branch);
    url.query_pairs_mut()
        .append_pair("filename", file)
        .append_pair("value", source);
    Ok(url.into())
}

#[derive(Debug)]
struct RunnerNotFound;
impl std::fmt::Display for RunnerNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GitHub couldn’t confirm runner removal.")
    }
}
impl std::error::Error for RunnerNotFound {}

impl Github {
    /// Point test requests at a loopback listener on the supplied port. Infallible.
    #[cfg(test)]
    pub(crate) fn use_test_server(&mut self, port: u16) {
        self.base = format!("http://127.0.0.1:{port}");
    }

    /// Return the saved numeric GitHub repository ID for an App-connected project, if any.
    /// Reads only in-memory settings and cannot fail.
    pub(crate) fn repo_id(&self) -> Option<u64> {
        self.access.as_ref().and_then(|a| a.project_id())
    }

    /// Return the storage key for this authorization, preserving the supplied
    /// project name for developer credentials. No network access or errors.
    pub(crate) fn storage_key(&self, project: &str) -> String {
        self.access
            .as_ref()
            .map(|a| a.storage_key())
            .unwrap_or_else(|| project.to_owned())
    }
    /// Scope a client to one repository. Reject malformed names and missing credentials.
    pub(crate) fn new(repo: &str, token: String) -> Result<Self> {
        ensure!(valid_repo(repo), "Expected owner/project");
        ensure!(!token.trim().is_empty(), "Connect GitHub first");
        let client = crate::connection::client()?;
        Ok(Self {
            client,
            token,
            access: None,
            verification: Default::default(),
            access_warning: Default::default(),
            base: format!("https://api.github.com/repos/{repo}"),
        })
    }

    /// Bind an app installation to its selected repository. Reject invalid project names.
    pub(crate) fn installed(selection: crate::connection::Selection) -> Result<Self> {
        let mut client = Self::new(&selection.project, "app".into())?;
        client.access = Some(selection.access());
        Ok(client)
    }
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        raw: bool,
    ) -> Result<Value> {
        let mut retried = false;
        let res = loop {
            let token = match &self.access {
                Some(access) => access.token(&self.client).await?,
                None => self.token.clone(),
            };
            let mut req = self
                .client
                .request(method.clone(), format!("{}{path}", self.base))
                .bearer_auth(&token)
                .header(
                    "Accept",
                    if raw {
                        "application/vnd.github.raw+json"
                    } else {
                        "application/vnd.github+json"
                    },
                );
            if let Some(data) = &body {
                req = req.json(data)
            }
            let response = req.send().await.context(Issue::Connection)?;
            if response.status() == StatusCode::UNAUTHORIZED
                && let Some(access) = &self.access
            {
                access.invalidate(&token).await;
                // Retry a read once. Never repeat a dispatch or registration.
                if !retried && method == Method::GET {
                    retried = true;
                    continue;
                }
            }
            break response;
        };
        if path == "/commits/HEAD"
            && matches!(res.status(), StatusCode::CONFLICT | StatusCode::NOT_FOUND)
        {
            return Err(Issue::Revision.into());
        }
        if let Some(issue) = Issue::classify(&res, path.is_empty(), false) {
            return Err(issue.into());
        }
        if method == Method::DELETE && res.status() == StatusCode::NOT_FOUND {
            // A missing response can also mean access changed. Recheck the
            // complete runner list before reporting that cleanup succeeded.
            return Err(RunnerNotFound.into());
        }
        if raw && res.status() == StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        if !res.status().is_success() {
            bail!(
                "GitHub returned {} for {} {}",
                res.status(),
                method,
                path.split('?').next().unwrap_or("")
            );
        }
        let bytes = res.bytes().await?;
        if raw {
            return Ok(Value::String(String::from_utf8(bytes.to_vec())?));
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).context("Invalid GitHub response")
    }
    async fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None, false).await
    }

    /// Return the last explicit access check warning for this project, if any.
    /// Only fixed explanations are stored. No network requests or errors.
    pub(crate) fn access_warning(&self) -> Option<String> {
        self.access_warning.lock().unwrap().clone()
    }

    /// Check GitHub reads using a fresh project credential when using an app.
    /// Return a safe explanation on failure. Never dispatch a job or change permissions.
    pub(crate) async fn verify_access(&self) -> Result<()> {
        let _guard = self
            .verification
            .try_lock()
            .context("An access check is already running for this project.")?;
        let mut probe = self.clone();
        probe.access = self.access.as_ref().map(crate::connection::Access::fresh);
        let result: Result<()> = async {
            probe.private_head(None).await?;
            probe.require_runner_list().await
        }
        .await;
        let warning=result.err().map(|error|Issue::warning(&error,
            "Could not verify GitHub access. Check the saved connection and that this is the same active private project."));
        *self.access_warning.lock().unwrap() = warning.clone();
        if let Some(message) = warning {
            bail!("{message}")
        }
        Ok(())
    }

    // Use the same project-scoped credential as a build. Reading one page
    // checks visibility without registering a runner or claiming write access.
    async fn require_runner_list(&self) -> Result<()> {
        match self.get("/actions/runners?per_page=1&page=1").await {
            Ok(list) if list["runners"].is_array() => Ok(()),
            Err(error) => match error.downcast_ref::<Issue>() {
                Some(Issue::Permission) => Err(Issue::RunnerPermission.into()),
                Some(_) => Err(error),
                None => Err(Issue::RunnerList.into()),
            },
            _ => Err(Issue::RunnerList.into()),
        }
    }

    /// Check a selected project ID and runner list before connecting. Return
    /// branch, revision and repository ID, or a read or identity error. Never
    /// register a runner or modify GitHub.
    pub(crate) async fn inspect_connection(&self, expected: u64) -> Result<(String, String, u64)> {
        let head = self.private_head(Some(expected)).await?;
        self.require_runner_list().await?;
        Ok(head)
    }

    /// Return the current default branch and commit only for a private project with the exact check.
    pub(crate) async fn inspect(&self, scenario: Scenario) -> Result<(String, String, u64)> {
        self.inspect_for(scenario, None).await
    }

    async fn inspect_for(
        &self,
        scenario: Scenario,
        expected: Option<u64>,
    ) -> Result<(String, String, u64)> {
        let head = self.private_head(expected).await?;
        self.inspect_workflow(scenario, head).await
    }

    async fn inspect_workflow(
        &self,
        scenario: Scenario,
        (branch, sha, id): (String, String, u64),
    ) -> Result<(String, String, u64)> {
        let (file, source) = workflow(scenario);
        let text = self
            .request(
                Method::GET,
                &format!("/contents/.github/workflows/{file}?ref={sha}"),
                None,
                true,
            )
            .await?;
        if text.is_null() {
            return Err(WorkflowIssue::Missing(branch).into());
        }
        let actual = text.as_str().context("Could not read the check file")?;
        if !supported(scenario, actual) {
            return Err(WorkflowIssue::Changed(Difference::describe(sha, actual, source)).into());
        }
        Ok((branch, sha, id))
    }

    /// Verify the repository is private, active, non-fork, and matches any expected ID.
    /// Return its default branch, HEAD commit SHA, and numeric repository ID.
    pub(crate) async fn private_head(&self, expected: Option<u64>) -> Result<(String, String, u64)> {
        let repo = self.get("").await?;
        let id = repo["id"].as_u64().context("Missing repository identity")?;
        // Check identity before looking for a workflow or offering an editor link.
        let saved = self.access.as_ref().and_then(|access| access.project_id());
        ensure!(
            expected.is_none_or(|wanted| wanted == id) && saved.is_none_or(|wanted| wanted == id),
            Issue::Identity
        );
        ensure!(
            repo["private"] == true && repo["archived"] == false && repo["fork"] == false,
            "Choose an active private project that is not a fork"
        );
        let branch = repo["default_branch"]
            .as_str()
            .filter(|name| !name.is_empty())
            .context(Issue::Revision)?
            .to_owned();
        let head = self.get("/commits/HEAD").await?;
        let sha = head["sha"].as_str().context("Missing commit")?.to_owned();
        ensure!(
            !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid commit"
        );
        Ok((branch, sha, id))
    }

    /// Read the selected project's workflow. Return readiness or a preview for manual review.
    /// Offer creation only for a missing file. Propagate access and network failures.
    pub(crate) async fn project_setup(&self, project: &str) -> Result<Value> {
        self.review(project, Scenario::Project, None).await
    }

    /// Check a workflow for the named project and optional expected GitHub repository ID.
    /// Return a review preview for missing or changed files and reject changed identities.
    pub(crate) async fn review(
        &self,
        project: &str,
        scenario: Scenario,
        expected: Option<u64>,
    ) -> Result<Value> {
        let (file, source) = workflow(scenario);
        let inspection = match (scenario, expected) {
            (Scenario::Check, Some(id)) => self.inspect_connection(id).await,
            _ => self.inspect_for(scenario, expected).await,
        };
        match inspection {
            Ok((branch, revision, _)) if scenario == Scenario::Project => {
                self.preview_tests(&revision, Some((project, &branch)), None)
                    .await
            }
            Ok(_) => Ok(json!({"state":"ready"})),
            Err(error) => match error.downcast_ref::<WorkflowIssue>() {
                Some(WorkflowIssue::Missing(branch)) => Ok(json!({
                    "state":"missing","file":format!(".github/workflows/{file}"),"source":source,
                    "editor":editor(project,branch,scenario)?
                })),
                Some(WorkflowIssue::Changed(diff)) => Ok(json!({
                    "state":"changed","file":format!(".github/workflows/{file}"),"source":source,
                    "message":diff.message,"existing":diff.link(project,scenario)?
                })),
                None => Err(error),
            },
        }
    }

    /// Dispatch the validated check and return its ID when GitHub includes it in the reply.
    pub(crate) async fn dispatch(&self, job: &Job, branch: &str) -> Result<Option<u64>> {
        let (file, _) = workflow(job.scenario);
        let inputs = if job.scenario == Scenario::Project {
            json!({"ticket":job.name})
        } else {
            json!({"ticket":job.name,"scenario":job.scenario})
        };
        let reply = self
            .request(
                Method::POST,
                &format!("/actions/workflows/{file}/dispatches"),
                Some(json!({"ref":branch,"inputs":inputs})),
                false,
            )
            .await?;
        Ok(reply["workflow_run_id"].as_u64())
    }
    // A busy workflow can push the original ticket off the first page while
    // the manager is offline. Limit reads to ten pages and allow clock skew.
    async fn find_ticket(&self, file: &str, title: &str, started: u64) -> Result<Option<Value>> {
        use time::{OffsetDateTime, format_description::well_known::Rfc3339};
        for page in 1..=10 {
            let reply = self.get(&format!(
                "/actions/workflows/{file}/runs?event=workflow_dispatch&per_page=100&page={page}"
            )).await?;
            let rows = reply["workflow_runs"].as_array().context("Missing runs")?;
            if let Some(row) = rows.iter().find(|r| r["display_title"] == title) {
                return Ok(Some(row.clone()));
            }
            let oldest = rows
                .last()
                .and_then(|row| row["created_at"].as_str())
                .and_then(|stamp| OffsetDateTime::parse(stamp, &Rfc3339).ok())
                .and_then(|stamp| u64::try_from(stamp.unix_timestamp()).ok());
            if rows.len() < 100 || oldest.is_some_and(|t| t < started.saturating_sub(300)) {
                return Ok(None);
            }
        }
        bail!("Could not verify the original request in the latest 1,000 runs. Check GitHub.")
    }

    /// Find a dispatch by its unique title and verify the commit before authorizing a worker.
    pub(crate) async fn run(&self, job: &Job) -> Result<Option<Value>> {
        let (file, _) = workflow(job.scenario);
        let title = format!("GitterUp {}", job.name);
        let run = if let Some(id) = job.run_id {
            self.get(&format!("/actions/runs/{id}")).await?
        } else {
            let Some(row) = self.find_ticket(file, &title, job.started).await? else {
                return Ok(None);
            };
            row
        };
        if job.queued_job.is_some() {
            ensure!(queue::matches(job, &run), "The queued build changed");
            return Ok(Some(run));
        }
        ensure!(
            run["display_title"] == title
                && run["run_attempt"] == 1
                && job.run_id.is_none_or(|id| run["id"] == id)
                && run["event"] == "workflow_dispatch"
                && run["path"] == format!(".github/workflows/{file}")
                && run["head_sha"] == job.sha,
            "GitHub queued a different revision. No worker was assigned"
        );
        Ok(Some(run))
    }
    /// Check that the job for this run belongs to our registration.
    /// Return live and failed steps separately. Rejects mismatched worker IDs and names.
    pub(crate) async fn progress(&self, job: &Job) -> Result<Progress> {
        let id = job.run_id.context("Missing workflow run")?;
        let jobs = self.get(&format!("/actions/runs/{id}/jobs?per_page=100")).await?;
        assignment(job, &jobs)
    }

    /// Fetch the specific GitHub Actions job object for a queued job by ID.
    /// Return None if not found in the run's job list, or propagate API errors.
    pub(crate) async fn queued_job_record(&self, job: &Job) -> Result<Option<Value>> {
        let id = job.run_id.context("Missing workflow run")?;
        let target = job.queued_job.context("Missing queued job ID")?;
        let reply = self
            .get(&format!("/actions/runs/{id}/jobs?per_page=100"))
            .await?;
        Ok(reply["jobs"]
            .as_array()
            .and_then(|jobs| jobs.iter().find(|item| item["id"].as_u64() == Some(target)))
            .cloned())
    }

    /// Register a one-job worker. Return its numeric ID and private registration or an API error.
    pub(crate) async fn registration(&self, job: &Job) -> Result<(u64, String)> {
        let name = &job.name;
        let label = if job.queued_job.is_some() {
            job.queued_label
                .clone()
                .unwrap_or_else(|| queue::CHECK_LABEL.to_owned())
        } else {
            name.clone()
        };
        let v=self.request(Method::POST,"/actions/runners/generate-jitconfig",
            Some(json!({"name":name,"runner_group_id":1,"labels":["self-hosted",job.os.label(),job.arch,label],"work_folder":"_work"})),false).await?;
        Ok((
            v["runner"]["id"].as_u64().context("Missing runner ID")?,
            v["encoded_jit_config"]
                .as_str()
                .context("No registration returned")?
                .to_owned(),
        ))
    }
    /// Recheck the original workflow before cancelling a failed assignment.
    /// Leave unclaimed GitHub requests alone. A changed run, unverified worker
    /// or failed API request returns an error without retrying the build.
    pub(crate) async fn cancel_after_error(&self, job: &Job) -> Result<()> {
        let id = job.run_id.context("Missing run")?;
        if job.queued_job.is_some() && job.runner_id.is_none() {
            return Ok(());
        }
        let run = self.run(job).await?.context("Run disappeared")?;
        if run["status"] == "completed" {
            return Ok(());
        }
        if job.queued_job.is_some() {
            self.progress(job).await?;
        }
        self.cancel(id).await
    }

    /// Cancel an owned workflow run by ID unless it has already concluded.
    pub(crate) async fn cancel(&self, id: u64) -> Result<()> {
        self.request(
            Method::POST,
            &format!("/actions/runs/{id}/cancel"),
            None,
            false,
        )
        .await?;
        Ok(())
    }
    /// Remove only this job’s registration. GitHub may still show a disconnected
    /// runner as busy during cancellation. Recheck until it leaves or becomes
    /// idle. Return an error on timeout, a changed identity or API failure.
    pub(crate) async fn remove(&self, job: &Job) -> Result<()> {
        self.wait_for_release(job, std::time::Duration::from_secs(10), 42)
            .await
    }
    async fn wait_for_release(
        &self,
        job: &Job,
        delay: std::time::Duration,
        retries: u32,
    ) -> Result<()> {
        for attempt in 0..=retries {
            if self.remove_idle(job).await? {
                return Ok(());
            }
            ensure!(
                attempt < retries,
                "GitHub still reports this runner as busy. Retry cleanup after the run ends."
            );
            tokio::time::sleep(delay).await;
        }
        unreachable!()
    }
    async fn remove_idle(&self, job: &Job) -> Result<bool> {
        let mut page = 1;
        let mut verifying = false;
        loop {
            let list = self
                .get(&format!("/actions/runners?per_page=100&page={page}"))
                .await?;
            let rows = list["runners"]
                .as_array()
                .context("Unable to list runners")?;
            if let Some(r) = rows.iter().find(|r| r["name"] == job.name) {
                let id = r["id"].as_u64().context("Missing runner ID")?;
                ensure!(
                    job.runner_id.is_none_or(|saved| saved == id),
                    "Runner identity changed"
                );
                ensure!(
                    !verifying,
                    "GitHub still lists this runner. Check access and retry cleanup."
                );
                if r["busy"].as_bool().context("Missing runner status")? {
                    return Ok(false);
                }
                let result = self
                    .request(
                        Method::DELETE,
                        &format!("/actions/runners/{id}"),
                        None,
                        false,
                    )
                    .await;
                if let Err(error) = result {
                    if !error.is::<RunnerNotFound>() {
                        return Err(error);
                    }
                    verifying = true;
                    page = 1;
                    continue;
                }
                return Ok(true);
            }
            if rows.len() < 100 {
                return Ok(true);
            }
            page += 1;
        }
    }
}
#[test]
fn repository_paths() {
    assert!(valid_repo("sample-org/demo.app"));
    for bad in [
        "org/..",
        "org/",
        "/a",
        "a/b/c",
        "a/%2F",
        "a/b?x",
        "org/project#1",
    ] {
        assert!(!valid_repo(bad))
    }
}

// Use the assigned job's clock. A workflow run also includes queue time.
fn execution_seconds(actual: &Value) -> Option<u64> {
    interval(actual, "started_at", "completed_at")
}

fn interval(actual: &Value, start: &str, end: &str) -> Option<u64> {
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    if actual["status"] != "completed" {
        return None;
    }
    let timestamp = |key: &str| OffsetDateTime::parse(actual[key].as_str()?, &Rfc3339).ok();
    let elapsed = timestamp(end)? - timestamp(start)?;
    std::time::Duration::try_from(elapsed)
        .ok()
        .map(|d| d.as_secs())
}

#[test]
fn measure_only_completed_job_intervals() {
    let mut job = json!({"status":"completed","started_at":"2026-01-01T23:59:59Z","completed_at":"2026-01-02T01:01:03+01:00"});
    assert_eq!(execution_seconds(&job), Some(64));
    assert_eq!(interval(&job, "created_at", "started_at"), None);
    job["created_at"] = json!("2026-01-01T23:59:45Z");
    assert_eq!(interval(&job, "created_at", "started_at"), Some(14));
    job["created_at"] = job["completed_at"].clone();
    assert_eq!(interval(&job, "created_at", "started_at"), None);
    job["status"] = json!("in_progress");
    assert_eq!(execution_seconds(&job), None);
    job["status"] = json!("completed");
    job["completed_at"] = job["started_at"].clone();
    assert_eq!(execution_seconds(&job), Some(0));
    for invalid in [json!(null), json!("bad"), json!("2026-01-01T23:59:58Z")] {
        job["completed_at"] = invalid;
        assert_eq!(execution_seconds(&job), None);
    }
}

pub(crate) struct Progress {
    pub(crate) execution_seconds: Option<u64>,
    pub(crate) github_wait: Option<u64>,
    pub(crate) id: Option<u64>,
    pub(crate) active: Option<String>,
    pub(crate) failed: Option<String>,
}

fn assignment(job: &Job, reply: &Value) -> Result<Progress> {
    let jobs = reply["jobs"].as_array().context("Missing workflow jobs")?;
    let actual = if let Some(target) = job.queued_job {
        jobs.iter()
            .find(|item| item["id"].as_u64() == Some(target))
            .context("Expected the queued job in this workflow run")?
    } else {
        ensure!(
            jobs.len() == 1 && reply["total_count"] == 1,
            "Expected one job for this check"
        );
        &jobs[0]
    };
    ensure!(
        job.runner_id.is_some()
            && job.queued_job.is_none_or(|id| actual["id"] == id)
            && actual["runner_id"].as_u64() == job.runner_id
            && actual["runner_name"] == job.name,
        "Could not verify which computer ran the check"
    );
    let step = |field: &str, value: &str| {
        actual["steps"]
            .as_array()?
            .iter()
            .find(|item| item[field] == value)?["name"]
            .as_str()
            .map(str::to_owned)
    };
    Ok(Progress {
        execution_seconds: execution_seconds(actual),
        github_wait: interval(actual, "created_at", "started_at"),
        id: actual["id"].as_u64(),
        active: step("status", "in_progress"),
        failed: step("conclusion", "failure"),
    })
}

#[test]
fn verify_assignment() {
    let mut job = Job::new("demo/project", Scenario::Project);
    job.runner_id = Some(18);
    let mut v = json!({"total_count":1,"jobs":[{"runner_name":job.name,"runner_id":18,"steps":[{"name":"Build","status":"in_progress"}]}]});
    let live = assignment(&job, &v).unwrap();
    assert_eq!(live.active.as_deref(), Some("Build"));
    assert!(live.failed.is_none());
    v["jobs"][0]["id"] = json!(121);
    v["jobs"][0]["steps"] = json!([
        {"name":"Still running","status":"in_progress"},
        {"name":"Read this revision","conclusion":"failure"},
        {"name":"Cleanup","conclusion":"failure"}
    ]);
    let report = assignment(&job, &v).unwrap();
    assert_eq!(report.id, Some(121));
    assert_eq!(report.failed.as_deref(), Some("Read this revision"));
    v["jobs"][0]["runner_id"] = json!(19);
    assert!(assignment(&job, &v).is_err());
    assert!(assignment(&job, &json!({"total_count":0,"jobs":[]})).is_err());
}

#[tokio::test]
async fn only_cancel_a_verified_queue_assignment_after_listener_loss() {
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut gh = Github::new("example/demo", "unused".into()).unwrap();
    gh.use_test_server(listener.local_addr().unwrap().port());
    let mut job = Job::new("example/demo", Scenario::Project);
    job.run_id = Some(42);
    job.queued_job = Some(18);
    job.repo_id = Some(5);
    job.sha = "abc".into();
    job.branch = Some("main".into());
    let name = job.name.clone();
    let head_repo = Arc::new(AtomicUsize::new(5));
    let head = head_repo.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let cancelled = count.clone();
    let routes=Router::new()
        .route("/actions/runs/42",get(move || {
            let run=json!({"id":42,"status":"in_progress","display_title":"Build",
                "event":"pull_request","path":".github/workflows/ci.yml",
                "run_attempt":1,"head_branch":"main","head_sha":"abc",
                "repository":{"id":5},"head_repository":{"id":head.load(Ordering::SeqCst)}});
            async move {Json(run)}
        }))
        .route("/actions/runs/42/jobs",get(move || {
            let jobs=json!({"total_count":1,"jobs":[{"id":18,"runner_id":77,"runner_name":name}]});
            async move {Json(jobs)}
        }))
        .route("/actions/runs/42/cancel",post(move || {
            cancelled.fetch_add(1,Ordering::SeqCst);
            async {StatusCode::NO_CONTENT}
        }));
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    gh.cancel_after_error(&job).await.unwrap();
    job.runner_id = Some(76);
    assert!(gh.cancel_after_error(&job).await.is_err());
    job.runner_id = Some(77);
    head_repo.store(99, Ordering::SeqCst);
    assert!(gh.cancel_after_error(&job).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 0);
    head_repo.store(5, Ordering::SeqCst);
    gh.cancel_after_error(&job).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn busy_registration_is_rechecked_before_removal() {
    use axum::{
        Json, Router,
        routing::{delete, get},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut gh = Github::new("example/sample", "unused".into()).unwrap();
    gh.base = format!("http://{}", listener.local_addr().unwrap());
    let mut job = Job::new("example/sample", Scenario::Project);
    job.runner_id = Some(42);
    let name = job.name.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let reads = count.clone();
    let removed = Arc::new(AtomicUsize::new(0));
    let deletes = removed.clone();
    let routes = Router::new()
        .route(
            "/actions/runners",
            get(move || {
                let busy = reads.fetch_add(1, Ordering::SeqCst) < 2;
                let value = json!({"runners":[{"name":name,"id":42,"busy":busy}]});
                async move { Json(value) }
            }),
        )
        .route(
            "/actions/runners/42",
            delete(move || {
                deletes.fetch_add(1, Ordering::SeqCst);
                async { StatusCode::NO_CONTENT }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let delay = std::time::Duration::from_millis(1);
    assert!(gh.wait_for_release(&job, delay, 0).await.is_err());
    assert_eq!(removed.load(Ordering::SeqCst), 0);
    gh.wait_for_release(&job, delay, 2).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert_eq!(removed.load(Ordering::SeqCst), 1);
    job.runner_id = Some(99);
    assert!(gh.wait_for_release(&job, delay, 1).await.is_err());
    assert_eq!(removed.load(Ordering::SeqCst), 1);
    server.abort();
}

#[test]
fn workflow_comparison_keeps_private_lines_out_of_the_preview() {
    let describe = |actual| Difference::describe("abc123".into(), actual, "one\ntwo\n");
    let diff = describe("one\nprivate detail\n");
    assert_eq!(diff.message, "The first difference is on line 2.");
    assert!(!format!("{diff:?}").contains("private detail"));
    assert_eq!(
        diff.link("example/site", Scenario::Check).unwrap(),
        "https://github.com/example/site/blob/abc123/.github/workflows/gitterup-check.yml#L2"
    );
    assert!(diff.link("example/site?query", Scenario::Check).is_err());
    assert!(describe("one\r\ntwo\r\n").message.contains("line endings"));
    assert!(describe("one\ntwo").message.contains("final line break"));
    assert!(
        describe("one\ntwo\n\n")
            .message
            .contains("final line break")
    );
    assert!(describe("").message.contains("empty"));
    let early = describe("one\n");
    assert_eq!(early.line, 1);
    assert!(early.message.contains("line 2"));
}

#[tokio::test]
async fn preview_project_tests_without_writing_or_dispatching() {
    use axum::{Json, Router, routing::get};
    let (file, source) = workflow(Scenario::Project);
    for (status, contents, expected) in [
        (StatusCode::NOT_FOUND, "", "missing"),
        (StatusCode::OK, "different", "changed"),
        (StatusCode::OK, source, "ready"),
        (StatusCode::OK, COMBINED_PROJECT, "ready"),
        (StatusCode::FORBIDDEN, "", "error"),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut gh = Github::new("example/site", "test".into()).unwrap();
        gh.use_test_server(listener.local_addr().unwrap().port());
        let routes=Router::new()
            .route("/",get(||async {Json(json!({"private":true,"fork":false,"archived":false,"default_branch":"release/test","id":12}))}))
            .route("/commits/HEAD",get(||async {Json(json!({"sha":"abc"}))}))
            .route("/git/trees/abc", get(||async {Json(json!({"truncated":false,"tree":[
                {"path":"package.json","mode":"100644","type":"blob","size":50},
                {"path":"package-lock.json","mode":"100644","type":"blob","size":90}
            ]}))}))
            .route("/contents/package.json", get(|uri:axum::http::Uri|async move {
                assert_eq!(uri.query(),Some("ref=abc"));
                r#"{"scripts":{"test":"private command"}}"#
            }))
            .route(&format!("/contents/.github/workflows/{file}"),get(move |uri:axum::http::Uri| async move {
                assert_eq!(uri.query(),Some("ref=abc"));
                (status,contents)
            }));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let mismatch = gh
            .review("example/site", Scenario::Project, Some(11))
            .await
            .unwrap_err();
        assert!(mismatch.to_string().contains("identity changed"));
        let result = gh.project_setup("example/site").await;
        server.abort();
        if expected == "error" {
            assert!(result.is_err());
            continue;
        }
        let preview = result.unwrap();
        assert_eq!(preview["state"], expected);
        if expected == "ready" {
            assert_eq!(preview, json!({"state":"ready","plan":"npm"}));
        }
        if expected == "changed" {
            assert_eq!(
                preview["existing"],
                format!("https://github.com/example/site/blob/abc/.github/workflows/{file}#L1")
            );
            assert_eq!(preview["message"], "The first difference is on line 1.");
        }
        if expected == "missing" {
            let editor = reqwest::Url::parse(preview["editor"].as_str().unwrap()).unwrap();
            assert_eq!(editor.host_str(), Some("github.com"));
            assert_eq!(editor.path(), "/example/site/new/release%2Ftest");
            let fields = editor
                .query_pairs()
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(fields["filename"], format!(".github/workflows/{file}"));
            assert_eq!(fields["value"], source);
        } else {
            assert!(preview.get("editor").is_none());
        }
    }
}

#[tokio::test]
async fn rejected_app_credentials_retry_reads_once_and_never_replay_writes() {
    use axum::{
        Router,
        http::{HeaderMap, Uri},
    };
    use std::sync::{Arc, Mutex};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let selection = serde_json::from_value(json!({
        "app":{"id":1,"slug":"sample","owner":{"login":"example"}},
        "installation":2,"project":"example/project"
    }))
    .unwrap();
    let mut gh = Github::installed(selection).unwrap();
    gh.use_test_server(listener.local_addr().unwrap().port());
    gh.access.as_mut().unwrap().use_test_issuer();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let received = calls.clone();
    let routes = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap| async move {
            let token = headers["authorization"].to_str().unwrap();
            received
                .lock()
                .unwrap()
                .push(format!("{method} {} {token}", uri.path()));
            if uri.path() == "/read" && token == "Bearer example-1" {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::UNAUTHORIZED
            }
        },
    );
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    gh.get("/read").await.unwrap();
    let job = Job::new("example/project", Scenario::Project);
    assert!(gh.dispatch(&job, "main").await.is_err());
    assert!(gh.registration(&job).await.is_err());
    assert!(gh.cancel(12).await.is_err());
    assert!(gh.get("/revoked").await.is_err());
    server.abort();
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "GET /read Bearer example-0",
            "GET /read Bearer example-1",
            "POST /actions/workflows/gitterup-project.yml/dispatches Bearer example-1",
            "POST /actions/runners/generate-jitconfig Bearer example-2",
            "POST /actions/runs/12/cancel Bearer example-3",
            "GET /revoked Bearer example-4",
            "GET /revoked Bearer example-5",
        ]
    );
}

#[tokio::test]
async fn shared_transport_keeps_authorization_on_the_correct_request() {
    use axum::{Router, http::HeaderMap, routing::get};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut first = Github::new("first/example", "fixture-one".into()).unwrap();
    let mut second = Github::new("second/example", "fixture-two".into()).unwrap();
    first.use_test_server(port);
    second.use_test_server(port);
    let routes = Router::new()
        .route(
            "/one",
            get(|h: HeaderMap| async move {
                axum::Json(json!(
                    h["authorization"] == "Bearer fixture-one" && !h.contains_key("cookie")
                ))
            }),
        )
        .route(
            "/two",
            get(|h: HeaderMap| async move {
                axum::Json(json!(
                    h["authorization"] == "Bearer fixture-two" && !h.contains_key("cookie")
                ))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    assert_eq!(first.get("/one").await.unwrap(), true);
    assert_eq!(second.get("/two").await.unwrap(), true);
    let (one, two) = tokio::join!(first.get("/one"), second.get("/two"));
    assert_eq!(one.unwrap(), true);
    assert_eq!(two.unwrap(), true);
    server.abort();
}

#[tokio::test]
async fn ambiguous_delete_needs_a_fresh_runner_list() {
    use axum::{
        Json, Router,
        response::IntoResponse,
        routing::{delete, get},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    for outcome in ["denied", "present", "gone"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut gh = Github::new("example/project", "example".into()).unwrap();
        gh.use_test_server(listener.local_addr().unwrap().port());
        let mut job = Job::new("example/project", Scenario::Project);
        job.runner_id = Some(42);
        let name = job.name.clone();
        let reads = Arc::new(AtomicUsize::new(0));
        let calls = reads.clone();
        let routes = Router::new()
            .route(
                "/actions/runners",
                get(move || {
                    let repeat = calls.fetch_add(1, Ordering::SeqCst) > 0;
                    let list = json!({"runners":[{"id":42,"name":name,"busy":false}]});
                    async move {
                        match (repeat, outcome) {
                            (true, "denied") => StatusCode::FORBIDDEN.into_response(),
                            (true, "gone") => Json(json!({"runners":[]})).into_response(),
                            _ => Json(list).into_response(),
                        }
                    }
                }),
            )
            .route(
                "/actions/runners/42",
                delete(|| async { StatusCode::NOT_FOUND }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        assert_eq!(gh.remove(&job).await.is_ok(), outcome == "gone");
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        server.abort();
    }
}

#[tokio::test]
async fn access_probe_requires_a_matching_private_project_and_valid_runner_list() {
    use axum::{Json, Router, routing::get};
    for (id, private, list, success) in [
        (42, true, json!({"runners":[]}), true),
        (43, true, json!({"runners":[]}), false),
        (42, false, json!({"runners":[]}), false),
        (42, true, json!({"private":"sensitive response"}), false),
    ] {
        let selection = serde_json::from_value(json!({
            "app":{"id":1,"slug":"sample","owner":{"login":"example"}},
            "installation":2,"project":"example/site","ids":{"example/site":42}
        }))
        .unwrap();
        let mut gh = Github::installed(selection).unwrap();
        gh.access.as_mut().unwrap().use_test_issuer();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        gh.use_test_server(listener.local_addr().unwrap().port());
        let routes=Router::new()
            .route("/",get(move ||async move{Json(json!({"private":private,"fork":false,"archived":false,"default_branch":"main","id":id}))}))
            .route("/commits/HEAD",get(||async{Json(json!({"sha":"abc"}))}))
            .route("/actions/runners",get(move ||async move{Json(list)}));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        assert_eq!(gh.clone().verify_access().await.is_ok(), success);
        assert_eq!(gh.access_warning().is_none(), success);
        assert!(
            !gh.access_warning()
                .unwrap_or_default()
                .contains("sensitive")
        );
        server.abort();
    }
}
