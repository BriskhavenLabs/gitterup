//! GitHub App credentials stay on the manager. A project gets its own expiring token.
use crate::now;
use anyhow::{Context, Result, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::Mutex;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Registration {
    pub(crate) id: u64,
    pub(crate) slug: String,
    pub(crate) owner: Account,
}
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Account {
    pub(crate) login: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Selection {
    pub(crate) app: Registration,
    pub(crate) installation: u64,
    pub(crate) project: String,
}

#[derive(Clone)]
pub(crate) struct Access {
    selection: Selection,
    cache: Arc<Mutex<Option<(std::time::Instant, String)>>>,
}

#[cfg(target_os = "macos")]
const SERVICE: &str = "app.gitterup.github";

/// Store the registration key in the login keychain by app ID. Return an error if unavailable.
#[cfg(target_os = "macos")]
pub(crate) fn save_key(id: u64, key: &str) -> Result<()> {
    security_framework::passwords::set_generic_password(SERVICE, &id.to_string(), key.as_bytes())?;
    Ok(())
}
#[cfg(target_os = "macos")]
fn key(id: u64) -> Result<Vec<u8>> {
    Ok(security_framework::passwords::get_generic_password(
        SERVICE,
        &id.to_string(),
    )?)
}
/// Decline key storage on unsupported systems without writing to disk.
#[cfg(not(target_os = "macos"))]
pub(crate) fn save_key(_: u64, _: &str) -> Result<()> {
    anyhow::bail!("Keychain requires macOS")
}
#[cfg(not(target_os = "macos"))]
fn key(_: u64) -> Result<Vec<u8>> {
    anyhow::bail!("Keychain requires macOS")
}

/// Build an API client that refuses redirects and times out on stalled requests.
pub(crate) fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent("gitterup-local")
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

fn claims(id: u64, time: u64) -> Value {
    json!({"iat":time.saturating_sub(60),"exp":time+540,"iss":id.to_string()})
}
fn scope(project: Option<&str>) -> Result<Value> {
    match project {
        None => Ok(json!({"permissions":{"metadata":"read"}})),
        Some(repo) => {
            ensure!(crate::github::valid_repo(repo), "Invalid project");
            Ok(
                json!({"repositories":[repo.split_once('/').unwrap().1],"permissions":{"contents":"read","administration":"write","actions":"write","metadata":"read"}}),
            )
        }
    }
}

impl Registration {
    fn jwt(&self) -> Result<String> {
        use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
        let secret = EncodingKey::from_rsa_pem(&key(self.id)?)?;
        Ok(encode(
            &Header::new(Algorithm::RS256),
            &claims(self.id, now()),
            &secret,
        )?)
    }
    async fn mint(
        &self,
        client: &Client,
        installation: u64,
        project: Option<&str>,
    ) -> Result<String> {
        let value: Value = client
            .post(format!(
                "https://api.github.com/app/installations/{installation}/access_tokens"
            ))
            .bearer_auth(self.jwt()?)
            .json(&scope(project)?)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(value["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Missing installation token")?
            .to_owned())
    }
    /// Return the installation ID and all eligible private projects. Fail if access is incomplete.
    pub(crate) async fn projects(&self) -> Result<(u64, Vec<String>)> {
        let client = client()?;
        let installs: Vec<Value> = client
            .get("https://api.github.com/app/installations")
            .bearer_auth(self.jwt()?)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let id = installs
            .iter()
            .find(|v| v["account"]["login"] == self.owner.login && v["suspended_at"].is_null())
            .and_then(|v| v["id"].as_u64())
            .context("Waiting for installation")?;
        let token = self.mint(&client, id, None).await?;
        let mut names = Vec::new();
        for page in 1.. {
            let response: Value = client
                .get(format!(
                    "https://api.github.com/installation/repositories?per_page=100&page={page}"
                ))
                .bearer_auth(&token)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let rows = response["repositories"]
                .as_array()
                .context("Missing projects")?;
            for row in rows {
                if row["private"] == true
                    && row["fork"] == false
                    && row["archived"] == false
                    && let Some(name) = row["full_name"].as_str()
                    && crate::github::valid_repo(name)
                    && name.split_once('/').unwrap().0 == self.owner.login
                {
                    names.push(name.to_owned());
                }
            }
            if rows.len() < 100 {
                break;
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names.dedup();
        Ok((id, names))
    }
}

impl Selection {
    /// Read a saved project from the data folder. Report missing or malformed setup.
    pub(crate) fn load(root: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(
            &std::fs::read(root.join("project.json")).context("Connect a project first")?,
        )?)
    }
    /// Make an empty token cache for this installation and selected repository.
    pub(crate) fn access(self) -> Access {
        Access {
            selection: self,
            cache: Default::default(),
        }
    }
}

impl Access {
    /// Return a cached project token or request a fresh one. Propagate signing and API failures.
    pub(crate) async fn token(&self, client: &Client) -> Result<String> {
        let mut cache = self.cache.lock().await;
        if let Some((start, token)) = cache.as_ref()
            && start.elapsed() < Duration::from_secs(3000)
        {
            return Ok(token.clone());
        }
        let s = &self.selection;
        let start = std::time::Instant::now();
        let token = s.app.mint(client, s.installation, Some(&s.project)).await?;
        *cache = Some((start, token.clone()));
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_and_job_have_separate_permissions() {
        assert_eq!(
            scope(None).unwrap(),
            json!({"permissions":{"metadata":"read"}})
        );
        assert_eq!(
            scope(Some("example/alpha")).unwrap()["repositories"],
            json!(["alpha"])
        );
        assert!(scope(Some("example/alpha/beta")).is_err());
    }
    #[test]
    fn signing_window_accounts_for_clock_skew() {
        assert_eq!(claims(42, 1000), json!({"iat":940,"exp":1540,"iss":"42"}));
    }
}
