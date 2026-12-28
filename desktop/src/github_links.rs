//! Keep the dashboard on its loopback origin. Only the known GitHub review
//! and run links can leave the app, through the user's default browser.
use std::process::Command;
use tauri::Url;

fn project_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn positive(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u64>().is_ok_and(|n| n > 0)
}

fn workflow(file: &str) -> bool {
    matches!(file, "gitterup-check.yml" | "gitterup-project.yml")
}

/// Exact studio and sister-product URLs allowed to open in the user's browser.
const BRAND_URLS: &[&str] = &[
    "https://briskhavenlabs.com",
    "https://lovelyauth.com",
    "https://agendabell.com",
    "https://gitterup.com",
    "https://github.com/BriskhavenLabs/gitterup",
];

fn is_brand_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let normalized = url.as_str().trim_end_matches('/');
    BRAND_URLS.contains(&normalized)
}

pub(super) fn approved(url: &Url) -> bool {
    if is_brand_url(url) {
        return true;
    }
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let path: Vec<_> = url.path().split('/').skip(1).collect();
    let [owner, project, rest @ ..] = path.as_slice() else {
        return false;
    };
    if !project_part(owner) || !project_part(project) {
        return false;
    }
    match rest {
        ["actions", "runs", run] => {
            positive(run) && url.query().is_none() && url.fragment().is_none()
        }
        ["actions", "runs", run, "job", job] => {
            positive(run) && positive(job) && url.query().is_none() && url.fragment().is_none()
        }
        ["blob", revision, ".github", "workflows", file] => {
            project_part(revision)
                && workflow(file)
                && url.query().is_none()
                && url
                    .fragment()
                    .and_then(|f| f.strip_prefix('L'))
                    .is_some_and(positive)
        }
        ["new", branch] if !branch.is_empty() && url.fragment().is_none() => {
            let mut fields = url.query_pairs();
            let (Some((name, file)), Some((key, source)), None) =
                (fields.next(), fields.next(), fields.next())
            else {
                return false;
            };
            name == "filename"
                && key == "value"
                && !source.is_empty()
                && (file == ".gitterup/check.sh"
                    || file
                        .strip_prefix(".github/workflows/")
                        .is_some_and(workflow))
        }
        _ => false,
    }
}

// Keep the opener injectable so tests can exercise the full decision without
// launching a browser or visiting a project.
fn route(local: bool, url: &Url, open: impl FnOnce(&Url)) -> bool {
    if local {
        return true;
    }
    if approved(url) {
        open(url);
    }
    false
}

/// Return whether the dashboard can navigate to the requested URL. The caller
/// checks the current loopback origin. Hand GitHub links to macOS and keep the
/// dashboard open. On launch failure, show a local message without the URL.
pub(super) fn navigate(local: bool, url: &Url) -> bool {
    route(local, url, |target| {
        let target = target.clone();
        std::thread::spawn(move || {
            if !Command::new("/usr/bin/open")
                .arg(target.as_str())
                .status()
                .is_ok_and(|s| s.success())
            {
                let _=Command::new("/usr/bin/osascript")
                    .args(["-e",r#"display alert "Could not open GitHub" message "Choose Copy link and paste it into your browser.""#])
                    .status();
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_and_results_leave_the_dashboard_in_place() {
        let mut opened = Vec::new();
        for path in [
            "new/main?filename=.github%2Fworkflows%2Fgitterup-check.yml&value=one%0Atwo",
            "new/release%2Ftest?filename=.github%2Fworkflows%2Fgitterup-project.yml&value=name%3A+Test",
            "new/main?filename=.gitterup%2Fcheck.sh&value=cd+web",
            "blob/abc/.github/workflows/gitterup-project.yml#L3",
            "actions/runs/91",
            "actions/runs/91/job/125",
        ] {
            let address = format!("https://github.com/example/sample/{path}");
            let url = Url::parse(&address).unwrap();
            assert!(!route(false, &url, |u| opened.push(u.to_string())));
            assert_eq!(opened.last(), Some(&address));
        }
        assert_eq!(opened.len(), 6);
        let local = Url::parse("http://127.0.0.1:8080/#private").unwrap();
        assert!(route(true, &local, |_| panic!()));
        assert!(!route(false, &local, |_| panic!()));
    }

    #[test]
    fn unexpected_destinations_stay_closed() {
        for link in [
            "http://github.com/example/site/actions/runs/2",
            "https://github.com.invalid/example/site/actions/runs/2",
            "https://user@github.com/example/site/actions/runs/2",
            "https://github.com:9999/example/site/actions/runs/2",
            "https://github.com/example/site/actions/runs/2#private",
            "https://github.com/example/site/actions/runs/2/job/no",
            "https://github.com/example/site/new/main?filename=other&value=one",
            "https://github.com/example/site/new/main?filename=.gitterup/check.sh&value=one&extra=a",
            "https://github.com/login",
            "https://briskhavenlabs.com/unlisted",
            "http://lovelyauth.com",
            "file:///tmp/other",
        ] {
            assert!(!route(false, &Url::parse(link).unwrap(), |_| panic!()));
        }
    }

    #[test]
    fn brand_and_product_links_open_externally() {
        let mut opened = Vec::new();
        for link in BRAND_URLS {
            let url = Url::parse(link).unwrap();
            assert!(!route(false, &url, |u| opened.push(u.to_string())));
        }
        assert_eq!(opened.len(), BRAND_URLS.len());
    }
}
