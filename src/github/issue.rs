//! Safe explanations for the dashboard, history and automatic checks.
//! Never put response bodies, authentication URLs or request details in a warning.
use reqwest::{Response, StatusCode};

#[derive(Debug)]
pub(crate) enum Issue {
    Connection,
    Authorization,
    Expiration,
    SigningKey,
    Permission,
    RunnerPermission,
    RunnerList,
    Revision,
    Identity,
    Missing,
    Limit,
    Service,
    App,
    NotInstalled,
    Suspended,
    ListChanged,
}

impl std::error::Error for Issue {}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Connection => "Couldn’t reach GitHub. Check the manager’s internet connection.",
            Self::SigningKey if cfg!(target_os="macos") => "GitterUp can’t use the saved app key. Unlock the login Keychain on the manager Mac and check that GitterUp can access its key.",
            Self::SigningKey => "GitterUp can’t use the saved app key. Check that the matching key volume is mounted and readable.",
            Self::Expiration => "GitterUp couldn’t get a valid expiration time for GitHub access. Check the manager’s date and time, then try again.",
            Self::Authorization => "GitHub rejected the credential. Check your GitHub App installation or renew the developer token.",
            Self::RunnerPermission => "GitHub denied access to this project’s runner list. Ask the owner to check that the GitHub App can manage runners for this project.",
            Self::RunnerList => "GitterUp couldn’t read the list of build computers. Check the project’s GitHub Actions settings and try again.",
            Self::Revision => "GitHub couldn’t show the latest code. If the project is empty, add a README on GitHub. Otherwise check the default branch and try again.",
            Self::Identity => "Project identity changed. Refresh the project list and choose again.",
            Self::Permission => "GitHub denied access. Check project permissions and whether your organization requires approval.",
            Self::Missing => "GitHub couldn’t find this project. Check its name and whether it’s still shared with GitterUp.",
            Self::Limit => "GitHub is limiting requests. Wait before trying again.",
            Self::Service => "GitHub is temporarily unavailable. Try again later.",
            Self::NotInstalled => "GitHub did not show an installation for this account. Finish installing the app or ask an organization owner to review the request.",
            Self::Suspended => "GitHub shows this installation as suspended. Ask the account owner to restore access before trying again.",
            Self::ListChanged => "The list changed while loading. Refresh to see the complete list before choosing projects.",
            Self::App => "GitHub couldn’t grant access. Check that the app is installed and this project is still selected on GitHub.",
        })
    }
}

impl Issue {
    /// Classify a GitHub response, using the request type to explain a missing
    /// project or installation. Return None for unrelated statuses. No I/O.
    pub(crate) fn classify(response: &Response, project: bool, installation: bool) -> Option<Self> {
        let headers = response.headers();
        match response.status() {
            StatusCode::TOO_MANY_REQUESTS => Some(Self::Limit),
            StatusCode::FORBIDDEN
                if headers.contains_key("retry-after")
                    || headers
                        .get("x-ratelimit-remaining")
                        .is_some_and(|v| v == "0") =>
            {
                Some(Self::Limit)
            }
            StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY if installation => {
                Some(Self::App)
            }
            StatusCode::UNAUTHORIZED => Some(Self::Authorization),
            StatusCode::FORBIDDEN => Some(Self::Permission),
            StatusCode::NOT_FOUND if project => Some(Self::Missing),
            status if status.is_server_error() => Some(Self::Service),
            _ => None,
        }
    }

    /// Return a safe, actionable warning for a failed scan. Unknown errors
    /// use the supplied fallback instead of exposing internal details.
    pub(crate) fn warning(error: &anyhow::Error, fallback: &str) -> String {
        if let Some(issue) = error.downcast_ref::<Self>() {
            issue.to_string()
        } else if let Some(issue) = error.downcast_ref::<super::WorkflowIssue>() {
            issue.to_string()
        } else {
            fallback.to_owned()
        }
    }
}
