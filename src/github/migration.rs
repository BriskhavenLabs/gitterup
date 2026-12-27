//! Preview `runs-on`-only workflow routing patches with exact rollbacks.
use super::inventory::{RoutableJob, routable_jobs};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Serialize, Deserialize)]
pub(crate) struct Plan {
    pub(crate) steps: Vec<String>,
    pub(crate) forward: String,
    pub(crate) rollback: String,
    pub(crate) blocked: bool,
}

fn patch(file: &str, old: &str, new: &str) -> String {
    let path = format!(".github/workflows/{file}");
    let mut options = diffy::DiffOptions::new();
    options
        .set_original_filename(format!("a/{path}"))
        .set_modified_filename(format!("b/{path}"));
    options.create_patch(old, new).to_string()
}

fn line_parts(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

fn leading_spaces(text: &str) -> usize {
    text.bytes().take_while(|b| *b == b' ').count()
}

fn yaml_key(trimmed: &str) -> Option<&str> {
    let (key, _) = trimmed.split_once(':')?;
    let key = key.trim();
    let key = key
        .strip_prefix('"')
        .and_then(|k| k.strip_suffix('"'))
        .or_else(|| key.strip_prefix('\'').and_then(|k| k.strip_suffix('\'')))
        .unwrap_or(key);
    (!key.is_empty()).then_some(key)
}

/// Replace only the `runs-on` setting for each target job in a workflow file,
/// preserving triggers, comments, steps, permissions, environments and line endings.
/// Return None if any requested job's `runs-on` could not be rewritten into valid YAML.
fn rewrite_runs_on(source: &str, targets: &HashMap<&str, String>) -> Option<String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut out = String::with_capacity(source.len() + 64);
    let mut remaining: HashMap<&str, String> = targets.clone();
    let mut in_jobs = false;
    let mut jobs_indent: Option<usize> = None;
    let mut current_job: Option<String> = None;
    let mut prop_indent: Option<usize> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let (body, eol) = line_parts(line);
        let trimmed = body.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.push_str(line);
            i += 1;
            continue;
        }
        let indent = leading_spaces(body);
        if indent == 0 {
            in_jobs = trimmed == "jobs:"
                || trimmed
                    .strip_prefix("jobs:")
                    .is_some_and(|rest| rest.trim().is_empty() || rest.trim().starts_with('#'));
            jobs_indent = None;
            current_job = None;
            prop_indent = None;
            out.push_str(line);
            i += 1;
            continue;
        }
        if !in_jobs {
            out.push_str(line);
            i += 1;
            continue;
        }
        let job_col = *jobs_indent.get_or_insert(indent);
        if indent == job_col {
            current_job = yaml_key(trimmed).map(str::to_owned);
            prop_indent = None;
            out.push_str(line);
            i += 1;
            continue;
        }
        if indent > job_col
            && let Some(job_name) = current_job.as_deref()
        {
            let prop_col = *prop_indent.get_or_insert(indent);
            if indent == prop_col
                && let Some(after) = trimmed.strip_prefix("runs-on:")
                && let Some(runs_on) = remaining.remove(job_name)
            {
                let prefix = &body[..indent];
                out.push_str(&format!("{prefix}runs-on: {runs_on}{eol}"));
                i += 1;
                let value = after.trim();
                if value.is_empty() || value.starts_with('#') {
                    while i < lines.len() {
                        let (next_body, _) = line_parts(lines[i]);
                        let next_trim = next_body.trim();
                        if next_trim.is_empty() || next_trim.starts_with('#') {
                            break;
                        }
                        let next_indent = leading_spaces(next_body);
                        if next_indent > prop_col
                            || (next_indent == prop_col && next_trim.starts_with('-'))
                        {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
                continue;
            }
        }
        out.push_str(line);
        i += 1;
    }

    if !remaining.is_empty() || out == source {
        return None;
    }
    serde_saphyr::from_str::<Value>(&out).ok()?;
    Some(out)
}

/// Propose `runs-on`-only updates for compatible Ubuntu/Linux jobs across the
/// repository's workflow files, along with exact rollback patches.
/// Return a blocked plan if the listing is incomplete or a target cannot be safely rewritten.
pub(super) fn plan(
    entries: &[Value],
    sources: &HashMap<String, String>,
    remaining: usize,
) -> Plan {
    let mut result = Plan {
        steps: vec![],
        forward: String::new(),
        rollback: String::new(),
        blocked: false,
    };
    if remaining > 0
        || entries
            .iter()
            .any(|e| e["name"].as_str().is_none_or(str::is_empty))
    {
        result.blocked = true;
        result.steps.push(
            "The workflow list is incomplete. Review the remaining files before making changes."
                .into(),
        );
        return result;
    }
    let mut files: Vec<&str> = entries
        .iter()
        .filter_map(|e| e["name"].as_str())
        .filter(|name| sources.contains_key(*name))
        .collect();
    files.sort_unstable();

    for file in files {
        let source = &sources[file];
        let routable: Vec<RoutableJob> = routable_jobs(file, source);
        if routable.is_empty() {
            continue;
        }
        let targets: HashMap<&str, String> = routable
            .iter()
            .map(|r| (r.job.as_str(), r.target_runs_on()))
            .collect();
        let Some(updated) = rewrite_runs_on(source, &targets) else {
            result.blocked = true;
            result.steps.push(format!(
                "Review {file} manually. Could not safely update runs-on."
            ));
            continue;
        };
        for item in &routable {
            result.steps.push(format!(
                "Route {file} / {} to {} (was {}).",
                item.job,
                item.target_runs_on(),
                item.current_route
            ));
        }
        result.forward.push_str(&patch(file, source, &updated));
        result.rollback.push_str(&patch(file, &updated, source));
    }
    if result.blocked {
        result.forward.clear();
        result.rollback.clear();
    } else if result.steps.is_empty() {
        result.steps.push("No workflow changes needed.".into());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rewrites_only_runs_on_and_reverts_exactly() {
        let original = r#"name: Deploy
on:
  pull_request:
  push:
    branches: [develop]

jobs:
  check:
    name: Check
    runs-on: ubuntu-24.04
    steps:
      - run: npm test

  deploy:
    name: Deploy
    needs: check
    runs-on:
      - ubuntu-24.04
    permissions:
      id-token: write
    steps:
      - run: node deploy.mjs

  win-build:
    name: Windows Build
    runs-on: windows-latest
    steps:
      - run: cargo build --release

  mac-build:
    name: macOS Build
    runs-on: macos-latest
    steps:
      - run: swift test
"#;
        let sources = HashMap::from([("deploy.yml".to_owned(), original.to_owned())]);
        let entries = [json!({"type": "file", "name": "deploy.yml"})];
        let review = plan(&entries, &sources, 0);
        assert!(!review.blocked);
        assert_eq!(review.steps.len(), 4);
        let applied =
            diffy::apply(original, &diffy::Patch::from_str(&review.forward).unwrap()).unwrap();
        assert!(applied.contains("    runs-on: [self-hosted, Linux, gitterup]\n"));
        assert!(applied.contains("    runs-on: [self-hosted, Linux, gitterup-deploy]\n"));
        assert!(applied.contains("    runs-on: [self-hosted, Windows, X64, gitterup]\n"));
        assert!(applied.contains("    runs-on: [self-hosted, macOS, ARM64, gitterup]\n"));
        assert!(applied.contains("    permissions:\n      id-token: write\n"));
        assert!(applied.contains("    needs: check\n"));
        let reverted =
            diffy::apply(&applied, &diffy::Patch::from_str(&review.rollback).unwrap()).unwrap();
        assert_eq!(reverted, original);
    }

    #[test]
    fn incomplete_list_blocks_patch_export() {
        let sources = HashMap::from([(
            "ci.yml".to_owned(),
            "jobs:\n  build:\n    runs-on: ubuntu-latest\n".to_owned(),
        )]);
        assert!(plan(&[], &sources, 1).blocked);
        assert!(plan(&[json!({})], &sources, 0).blocked);
    }
}
