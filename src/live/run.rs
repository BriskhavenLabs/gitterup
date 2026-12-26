//! Submit once to the same manager used by the dashboard. Poll only that job.
use super::{Session, Summary, text};
use crate::{Job, Scenario};
use anyhow::{Context, Result, bail, ensure};
use reqwest::Method;
use std::{path::Path, time::Duration};
use uuid::Uuid;

fn endpoint(state: &Summary, scenario: Scenario, on: Option<&str>) -> Result<String> {
    let kind = match scenario {
        Scenario::Project => "project",
        Scenario::Check => "check",
        _ => bail!("Live runs support only check and project scenarios."),
    };
    let target = on.unwrap_or(if state.manager_only {
        "paired"
    } else {
        "local"
    });
    if target == "local" {
        ensure!(
            !state.manager_only,
            "This manager requires a paired computer."
        );
        return Ok(if kind == "project" {
            "project-check"
        } else {
            "jobs"
        }
        .into());
    }
    let worker = state
        .worker
        .as_ref()
        .context("No paired computer. Check machines list.")?;
    let id = worker
        .id
        .parse::<Uuid>()
        .context("Invalid paired computer ID.")?;
    if target == "available" {
        return Ok(format!("available/{id}/{kind}"));
    }
    if let Some(extra) = state
        .additional
        .iter()
        .find(|extra| extra.to_string() == target)
    {
        return Ok(format!("remote/{extra}/{kind}"));
    }
    if target == "either" {
        ensure!(!state.manager_only, "Choose paired on this manager.");
        return Ok(format!("either/{id}/{kind}"));
    }
    ensure!(
        target == "paired" || target == worker.id,
        "Choose local, paired, either, available or the exact ID from machines list."
    );
    Ok(format!("remote/{id}/{kind}"))
}

fn finish(job: &Job) -> Result<()> {
    ensure!(
        job.finished.is_some() && job.cleanup == "clean",
        "Cleanup needs attention. Check the dashboard before starting another run."
    );
    ensure!(
        job.result.as_deref() == Some("success"),
        "Check did not pass. See the dashboard for details."
    );
    Ok(())
}

/// Submit one machine or project check to the manager at root. Select a project
/// and optional computer, then report the exact job as JSON. Fail on ambiguity,
/// rejection, lost tracking, unsuccessful checks or unverified cleanup.
pub(crate) async fn submit(
    root: &Path,
    selected: Option<&str>,
    scenario: Scenario,
    on: Option<&str>,
) -> Result<()> {
    let session = Session::open(root)?;
    let state = session.read(selected).await?;
    ensure!(
        state.projects.len() == 1 || selected.is_some(),
        "Choose a project with --selected owner/project before run --live."
    );
    let path = endpoint(&state, scenario, on)?;
    let project = &state.project;
    let scope = [("project", project)];
    // Keep listening across status requests, including while the initial
    // reservation is in flight. A stop must refer to the returned job ID.
    let mut interrupt = tokio::spawn(tokio::signal::ctrl_c());
    let response = session
        .request(Method::POST, &path)
        .query(&scope)
        .send()
        .await
        .context("Could not confirm submission. Check status --live before trying again.")?;
    if response.status() == reqwest::StatusCode::CONFLICT {
        bail!(
            "Check refused. {}",
            text(&response.text().await.unwrap_or_default())
        )
    }
    ensure!(
        response.status().is_success(),
        "Manager rejected the request. Check status --live and the installed version."
    );
    let mut job: Job = response.json().await.context(
        "Could not identify the submitted job. Check status --live before trying again.",
    )?;
    ensure!(
        job.project == *project && job.scenario == scenario && crate::machine::valid(&job.name),
        "Unexpected job. Check the dashboard."
    );
    eprintln!(
        "{} · {} · {}",
        text(project),
        text(job.worker_name.as_deref().unwrap_or("This computer")),
        job.name
    );
    let mut stopping = false;
    let mut last = None;
    loop {
        let progress = (job.stage.clone(), job.run_id);
        if last.as_ref() != Some(&progress) {
            eprintln!(
                "{}{}",
                text(super::progress_label(&job)),
                job.run_id
                    .map(|id| format!(" · GitHub run {id}"))
                    .unwrap_or_default()
            );
            last = Some(progress);
        }
        if job.finished.is_some() {
            println!("{}", serde_json::to_string(&job)?);
            return finish(&job);
        }
        tokio::select! {
            _=tokio::time::sleep(Duration::from_secs(1))=>{},
            signal=&mut interrupt,if !stopping=>{
                signal??;
                stopping=true;
                let cancel=session.request(Method::POST,&format!("jobs/{}/cancel",job.name)).query(&scope).send().await;
                if cancel.is_ok_and(|r|r.status().is_success()){
                    eprintln!("Stop requested. Waiting for cleanup.");
                }else{
                    eprintln!("Could not confirm cancellation. Following the original check.");
                }
            }
        }
        let current = session
            .read(Some(project))
            .await
            .context("Lost contact. Check status --live before starting another run.")?;
        job = current
            .jobs
            .into_iter()
            .find(|j| j.name == job.name && j.project == *project)
            .context(
                "Could not find the original check. Open the dashboard before trying again.",
            )?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn available_and_exact_worker_requests_keep_the_displayed_identity() {
        let primary = Uuid::new_v4();
        let extra = Uuid::new_v4();
        let state: Summary = serde_json::from_value(serde_json::json!({
            "project":"example/site","projects":["example/site"],"managerOnly":true,
            "checksDisabled":false,"occupancy":{},"paused":[],"jobs":[],"recovering":[],
            "worker":{"name":"First","id":primary,"online":true},"additional":[extra]
        }))
        .unwrap();
        let path = |arg: &str| endpoint(&state, Scenario::Check, Some(arg));
        assert_eq!(
            path("available").unwrap(),
            format!("available/{primary}/check")
        );
        assert_eq!(path("paired").unwrap(), format!("remote/{primary}/check"));
        assert_eq!(
            path(&extra.to_string()).unwrap(),
            format!("remote/{extra}/check")
        );
        assert!(path(&Uuid::new_v4().to_string()).is_err());
    }

    #[test]
    fn require_both_success_and_cleanup() {
        let mut j = Job::new("example/site", Scenario::Project);
        j.result = Some("success".into());
        j.finished = Some(42);
        assert!(finish(&j).is_err());
        j.cleanup = "blocked".into();
        assert!(finish(&j).is_err());
        j.cleanup = "clean".into();
        assert!(finish(&j).is_ok());
        j.result = Some("cancelled".into());
        assert!(finish(&j).is_err());
    }
}
