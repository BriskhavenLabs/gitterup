//! Preview a parallel trial or an upgrade of recognized GitterUp files.
//! The planner never copies text from a user's custom workflow into a patch.
use super::{Scenario, workflow};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
        .set_original_filename(if old.is_empty() {
            "/dev/null".into()
        } else {
            format!("a/{path}")
        })
        .set_modified_filename(if new.is_empty() {
            "/dev/null".into()
        } else {
            format!("b/{path}")
        });
    options.create_patch(old, new).to_string()
}

/// Compare both reserved files in a complete directory listing with the bundled
/// templates. Use only sources read at the same revision. Return a blocked plan
/// if either file is ambiguous, unreadable or modified. No writes or errors.
pub(super) fn plan(
    entries: &[Value],
    sources: &std::collections::HashMap<String, String>,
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
    for (scenario, previous) in [
        (Scenario::Check, include_str!("legacy/gitterup-check.yml")),
        (
            Scenario::Project,
            include_str!("legacy/gitterup-project.yml"),
        ),
    ] {
        let (file, current) = workflow(scenario);
        let related = entries
            .iter()
            .filter(|e| {
                let name = e["name"].as_str().unwrap_or_default().to_ascii_lowercase();
                name == file || name == file.replace(".yml", ".yaml")
            })
            .collect::<Vec<_>>();
        let old = match related.as_slice() {
            [] => {
                result.steps.push(format!("Add {file} for a separate check on a temporary Linux computer. Existing builds keep their current routes."));
                ""
            }
            [entry]
                if entry["name"] == file
                    && entry["type"] == "file"
                    && entry["target"].is_null()
                    && sources.contains_key(file) =>
            {
                let source = &sources[file];
                if source == current {
                    result.steps.push(format!(
                        "Keep {file}. It already uses the current Linux worker."
                    ));
                    continue;
                }
                if scenario == Scenario::Project && source == super::COMBINED_PROJECT {
                    result.steps.push(format!("Optionally update {file} to show npm installation and test failures separately. The installed version still works."));
                    super::COMBINED_PROJECT
                } else if source != previous {
                    result.blocked = true;
                    result.steps.push(format!(
                        "Review {file} manually. Its contents differ from the known versions."
                    ));
                    continue;
                } else {
                    result.steps.push(format!("Update {file} from ARM64 only to ARM64 or x64 Linux. Verify your tools on each allowed computer."));
                    previous
                }
            }
            _ => {
                result.blocked = true;
                result.steps.push(format!(
                    "Review {file} manually. A matching name exists and cannot be safely updated."
                ));
                continue;
            }
        };
        result.forward.push_str(&patch(file, old, current));
        result.rollback.push_str(&patch(file, current, old));
    }
    if result.blocked {
        result.forward.clear();
        result.rollback.clear();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn never_export_when_a_target_is_unverified() {
        let sources = std::collections::HashMap::from([(
            "gitterup-check.yml".to_owned(),
            "custom script".to_owned(),
        )]);
        for name in [
            "gitterup-check.yml",
            "GitterUp-Check.yml",
            "gitterup-project.yaml",
        ] {
            let review = plan(&[json!({"type":"file","name":name})], &sources, 0);
            assert!(review.blocked && review.forward.is_empty() && review.rollback.is_empty());
            assert!(
                !serde_json::to_string(&review)
                    .unwrap()
                    .contains("custom script")
            );
        }
        assert!(plan(&[], &sources, 1).blocked);
        assert!(plan(&[json!({})], &sources, 0).blocked);
    }
    #[test]
    fn combined_project_upgrade_reverts_exactly() {
        let (name, current) = workflow(Scenario::Project);
        let (machine, check) = workflow(Scenario::Check);
        let old = super::super::COMBINED_PROJECT;
        let sources = std::collections::HashMap::from([
            (name.to_owned(), old.to_owned()),
            (machine.to_owned(), check.to_owned()),
        ]);
        let entries = [name, machine].map(|file| json!({"type":"file","name":file}));
        let review = plan(&entries, &sources, 0);
        assert!(!review.blocked);
        assert_eq!(
            diffy::apply(old, &diffy::Patch::from_str(&review.forward).unwrap()).unwrap(),
            current
        );
        assert_eq!(
            diffy::apply(current, &diffy::Patch::from_str(&review.rollback).unwrap()).unwrap(),
            old
        );
    }

    #[test]
    fn upgrade_both_known_files_and_preserve_other_jobs() {
        let mut files = Vec::new();
        let mut sources = std::collections::HashMap::new();
        for (name, old) in [
            (
                "gitterup-check.yml",
                include_str!("legacy/gitterup-check.yml"),
            ),
            (
                "gitterup-project.yml",
                include_str!("legacy/gitterup-project.yml"),
            ),
        ] {
            files.push(json!({"name":name,"type":"file"}));
            sources.insert(name.to_owned(), old.to_owned());
        }
        files.push(json!({"name":"production.yml","type":"file"}));
        let review = plan(&files, &sources, 0);
        assert!(!review.blocked);
        assert_eq!(
            review
                .forward
                .matches("-    runs-on: [self-hosted, Linux, ARM64,")
                .count(),
            2
        );
        assert_eq!(
            review
                .rollback
                .matches("+    runs-on: [self-hosted, Linux, ARM64,")
                .count(),
            2
        );
        assert!(!review.forward.contains("production.yml"));
        files.push(json!({"name":"gitterup-check.yaml","type":"file"}));
        assert!(plan(&files, &sources, 0).blocked)
    }
}
