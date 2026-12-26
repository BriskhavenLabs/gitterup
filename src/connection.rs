//! GitHub App credentials stay on the manager. A project gets its own expiring token.
use crate::{github::Issue, now};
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
    #[serde(default)]
    pub(crate) additional: Vec<String>,
    #[serde(default)]
    pub(crate) ids: std::collections::BTreeMap<String, u64>,
}

// Keep credentials in memory only. Never include their values in diagnostics.
struct InstallationToken {
    value: String,
    expires_at: u64,
    received: std::time::Instant,
}

impl InstallationToken {
    fn parse(response: &Value, current: u64) -> Result<Self> {
        let value = response["token"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .context(Issue::App)?;
        let expires_at = response["expires_at"]
            .as_str()
            .and_then(|date| {
                time::OffsetDateTime::parse(date, &time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .and_then(|date| u64::try_from(date.unix_timestamp()).ok())
            .context(Issue::Expiration)?;
        // Allow time for a request to finish, even with small clock differences.
        ensure!(expires_at.saturating_sub(current) > 60, Issue::Expiration);
        Ok(Self {
            value: value.to_owned(),
            expires_at,
            received: std::time::Instant::now(),
        })
    }

    fn reusable(&self, current: u64) -> bool {
        // Wall time accounts for sleep. Elapsed time caps reuse if the clock moves back.
        self.expires_at.saturating_sub(current) > 300
            && self.received.elapsed() < Duration::from_secs(3000)
    }

    #[cfg(test)]
    fn example(value: String) -> Self {
        Self {
            value,
            expires_at: now() + 3600,
            received: std::time::Instant::now(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Access {
    #[cfg(test)]
    test_issuer: Option<Arc<std::sync::atomic::AtomicUsize>>,
    selection: Selection,
    cache: Arc<Mutex<Option<InstallationToken>>>,
}

#[cfg(all(target_os = "macos", not(test)))]
const SERVICE: &str = "app.gitterup.github";
#[cfg(all(target_os = "macos", test))]
const SERVICE: &str = "app.gitterup.test.github";

/// Save a new registration's signing key by GitHub App ID. Fail on invalid
/// material, an existing entry or an unavailable Mac Keychain.
#[cfg(target_os = "macos")]
pub(crate) fn save_key(id: u64, key: &str) -> Result<()> {
    use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
    // Check the same signing operation used to contact GitHub before saving.
    signed_token(id, key.as_bytes())?;
    // The password setter updates existing entries. Registration must only add.
    ItemAddOptions::new(ItemAddValue::Data {
        class: ItemClass::generic_password(),
        data: core_foundation::data::CFData::from_buffer(key.as_bytes()),
    })
    .set_service(SERVICE)
    .set_account_name(id.to_string())
    .add()?;
    Ok(())
}
#[cfg(target_os = "macos")]
fn key(id: u64) -> Result<Vec<u8>> {
    Ok(security_framework::passwords::get_generic_password(
        SERVICE,
        &id.to_string(),
    )?)
}
/// Return whether this process uses the dedicated Compose key volume.
/// Takes no input and cannot fail. Native installations keep their own storage.
pub(crate) fn compose_storage() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::volume_keys::enabled()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
use crate::volume_keys::load as key;
#[cfg(target_os = "linux")]
pub(crate) use crate::volume_keys::save as save_key;

/// Decline key storage on unsupported systems without writing to disk.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn save_key(_: u64, _: &str) -> Result<()> {
    anyhow::bail!("Use the Mac app or Docker Compose")
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn key(_: u64) -> Result<Vec<u8>> {
    anyhow::bail!("Use the Mac app or Docker Compose")
}

/// Reuse the GitHub transport and system trust store across this process.
/// The client has no default credentials or cookies. Each request supplies
/// its own authorization. Return setup errors so a later call can retry.
pub(crate) fn client() -> Result<Client> {
    static TRANSPORT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    if let Some(existing) = TRANSPORT.get() {
        return Ok(existing.clone());
    }
    let transport = Client::builder()
        .user_agent("gitterup-local")
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    Ok(TRANSPORT.get_or_init(|| transport).clone())
}

fn claims(id: u64, time: u64) -> Value {
    json!({"iat":time.saturating_sub(60),"exp":time+540,"iss":id.to_string()})
}
fn scope(project: Option<(&str, Option<u64>)>) -> Result<Value> {
    match project {
        None => Ok(json!({"permissions":{"metadata":"read"}})),
        Some((repo, id)) => {
            ensure!(crate::github::valid_repo(repo), "Invalid project");
            let mut body = json!({"permissions":{"contents":"read","administration":"write","actions":"write","metadata":"read"}});
            if let Some(id) = id {
                body["repository_ids"] = json!([id]);
            } else {
                body["repositories"] = json!([repo.split_once('/').unwrap().1]);
            }
            Ok(body)
        }
    }
}

fn signed_token(id: u64, pem: &[u8]) -> Result<String> {
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    ensure!(id > 0, "Missing GitHub App ID");
    let secret = EncodingKey::from_rsa_pem(pem)?;
    Ok(encode(
        &Header::new(Algorithm::RS256),
        &claims(id, now()),
        &secret,
    )?)
}

#[cfg(all(test, target_os = "macos"))]
mod keychain_trial;

impl Registration {
    /// Check that this registration can sign before starting a Compose manager.
    /// No arguments. Return a recovery hint on missing or unreadable keys.
    pub(crate) fn check_storage(&self) -> Result<()> {
        if compose_storage() {
            self.jwt()
                .context("Restore the matching private key volume for this installation")?;
        }
        Ok(())
    }

    fn jwt(&self) -> Result<String> {
        key(self.id)
            .and_then(|pem| signed_token(self.id, &pem))
            .context(Issue::SigningKey)
    }
    async fn mint(
        &self,
        client: &Client,
        installation: u64,
        project: Option<(&str, Option<u64>)>,
    ) -> Result<InstallationToken> {
        let response = client
            .post(format!(
                "https://api.github.com/app/installations/{installation}/access_tokens"
            ))
            .bearer_auth(self.jwt()?)
            .json(&scope(project)?)
            .send()
            .await
            .context(Issue::Connection)?;
        if let Some(issue) = Issue::classify(&response, false, true) {
            return Err(issue.into());
        }
        let value: Value = response
            .error_for_status()
            .context(Issue::App)?
            .json()
            .await
            .context(Issue::App)?;
        InstallationToken::parse(&value, now())
    }
    // Keep the destination fixed. Never send a credential to a link from a response.
    async fn list_page(client: &Client, path: &str, token: &str, page: u64) -> Result<Value> {
        let response = client
            .get(format!(
                "https://api.github.com/{path}?per_page=100&page={page}"
            ))
            .bearer_auth(token)
            .send()
            .await
            .context(Issue::Connection)?;
        if let Some(issue) = Issue::classify(&response, false, true) {
            return Err(issue.into());
        }
        Ok(response.error_for_status()?.json().await?)
    }

    async fn installation(&self, client: &Client) -> Result<u64> {
        let mut seen = std::collections::HashSet::new();
        for page in 1.. {
            let value = Self::list_page(client, "app/installations", &self.jwt()?, page).await?;
            let rows = value.as_array().context("Missing installations")?;
            for row in rows {
                let id = row["id"].as_u64().context("Missing installation ID")?;
                ensure!(seen.insert(id), Issue::ListChanged);
                if row["account"]["login"] == self.owner.login {
                    ensure!(row["suspended_at"].is_null(), Issue::Suspended);
                    return Ok(id);
                }
            }
            if rows.len() < 100 {
                break;
            }
        }
        Err(Issue::NotInstalled.into())
    }

    /// Return the installation ID and all eligible private projects. Fail if access is incomplete.
    pub(crate) async fn projects(&self) -> Result<(u64, Vec<(String, u64)>)> {
        let client = client()?;
        let id = self.installation(&client).await?;
        let mut token = self.mint(&client, id, None).await?;
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut total = None;
        for page in 1.. {
            if page > 1 && !token.reusable(now()) {
                token = self.mint(&client, id, None).await?;
            }
            let response =
                Self::list_page(&client, "installation/repositories", &token.value, page).await?;
            if let Some(count) = response["total_count"].as_u64() {
                ensure!(total.is_none_or(|n| n == count), Issue::ListChanged);
                total = Some(count);
            }
            let rows = response["repositories"]
                .as_array()
                .context("Missing projects")?;
            for row in rows {
                let repo = row["id"].as_u64().context("Missing repository ID")?;
                ensure!(seen.insert(repo), Issue::ListChanged);
                if row["private"] == true
                    && row["fork"] == false
                    && row["archived"] == false
                    && let Some(name) = row["full_name"].as_str()
                    && crate::github::valid_repo(name)
                    && name.split_once('/').unwrap().0 == self.owner.login
                {
                    names.push((name.to_owned(), repo));
                }
            }
            if rows.len() < 100 || total == Some(seen.len() as u64) {
                break;
            }
        }
        ensure!(
            total.is_none_or(|n| n == seen.len() as u64),
            Issue::ListChanged
        );
        names.sort_by_key(|n| n.0.to_ascii_lowercase());
        ensure!(
            !names
                .windows(2)
                .any(|pair| pair[0].0.eq_ignore_ascii_case(&pair[1].0)),
            Issue::ListChanged
        );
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
    /// Return a client configuration for one name from the installation.
    /// Reject missing IDs except for older, single-project configuration files.
    pub(crate) fn scoped(&self, name: &str) -> Result<Self> {
        ensure!(
            name == self.project || self.additional.iter().any(|n| n == name),
            "Project is not selected"
        );
        ensure!(
            name.split_once('/')
                .is_some_and(|(owner, _)| owner == self.app.owner.login),
            "Project owner changed"
        );
        let mut ids = std::collections::BTreeMap::new();
        if let Some(id) = self.ids.get(name) {
            ids.insert(name.to_owned(), *id);
        } else {
            ensure!(
                self.additional.is_empty() && self.ids.is_empty(),
                "Missing project identity. Connect your projects again."
            );
        }
        Ok(Self {
            app: self.app.clone(),
            installation: self.installation,
            project: name.to_owned(),
            additional: vec![],
            ids,
        })
    }
    /// Make an empty token cache for this installation and selected repository.
    pub(crate) fn access(self) -> Access {
        Access {
            #[cfg(test)]
            test_issuer: None,
            selection: self,
            cache: Default::default(),
        }
    }
}

impl Access {
    /// Return an independent credential cache for an explicit connection test.
    /// No network requests, errors or changes to the active build credential.
    pub(crate) fn fresh(&self) -> Self {
        Self {
            cache: Default::default(),
            ..self.clone()
        }
    }

    /// Return the selected repository ID, or None for a legacy connection.
    /// Reads only saved settings and cannot fail.
    pub(crate) fn project_id(&self) -> Option<u64> {
        self.selection.ids.get(&self.selection.project).copied()
    }

    /// Build the local database key for this authorization. Uses only public
    /// identifiers and the project name, with no credentials or network calls.
    pub(crate) fn storage_key(&self) -> String {
        let s = &self.selection;
        format!(
            "app:{}:{}:{}:{}",
            s.app.id,
            s.installation,
            self.project_id().unwrap_or(0),
            s.project
        )
    }

    /// Replace keychain access in a test with sequential dummy credentials.
    /// Takes no inputs, returns nothing and cannot fail.
    #[cfg(test)]
    pub(crate) fn use_test_issuer(&mut self) {
        self.test_issuer = Some(Default::default());
    }

    /// Return a cached project token or request a fresh one. Propagate signing and API failures.
    pub(crate) async fn token(&self, client: &Client) -> Result<String> {
        #[cfg(test)]
        if let Some(issuer) = &self.test_issuer {
            return self
                .cached(async {
                    let id = issuer.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(InstallationToken::example(format!("example-{id}")))
                })
                .await;
        }
        let s = &self.selection;
        self.cached(s.app.mint(
            client,
            s.installation,
            Some((&s.project, self.project_id())),
        ))
        .await
    }

    /// Discard a rejected credential only if it is still current. A concurrent
    /// refresh or a different installation is unaffected. No return value or errors.
    pub(crate) async fn invalidate(&self, rejected: &str) {
        let mut cache = self.cache.lock().await;
        if cache
            .as_ref()
            .is_some_and(|current| current.value == rejected)
        {
            *cache = None;
        }
    }

    async fn cached(
        &self,
        mint: impl std::future::Future<Output = Result<InstallationToken>>,
    ) -> Result<String> {
        let mut cache = self.cache.lock().await;
        if let Some(token) = cache.as_ref()
            && token.reusable(now())
        {
            return Ok(token.value.clone());
        }
        *cache = None;
        let token = mint.await?;
        let value = token.value.clone();
        *cache = Some(token);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expiration_accounts_for_sleep_clock_changes_and_request_time() {
        let response = json!({"token":"private","expires_at":"1970-01-01T02:00:00+01:00"});
        let mut token = InstallationToken::parse(&response, 0).unwrap();
        assert!(token.reusable(3299));
        assert!(!token.reusable(3300));
        assert!(!token.reusable(7200));
        token.received -= Duration::from_secs(3001);
        assert!(!token.reusable(1));
        for bad in [
            response,
            json!({"token":"private"}),
            json!({"token":"private","expires_at":"private"}),
        ] {
            let error = InstallationToken::parse(&bad, 3540).err().unwrap();
            assert!(matches!(
                error.downcast_ref::<Issue>(),
                Some(Issue::Expiration)
            ));
            assert!(!error.to_string().contains("private"));
        }
    }

    #[tokio::test]
    async fn renewal_is_scoped_and_serialized() {
        let selection:Selection=serde_json::from_value(json!({"app":{"id":1,"slug":"sample","owner":{"login":"example"}},"installation":2,"project":"example/alpha"})).unwrap();
        let mut second = selection.clone();
        second.installation = 3;
        let a = selection.access();
        let b = second.access();
        let mint =
            |value: &'static str| async move { Ok(InstallationToken::example(value.to_owned())) };
        a.cached(mint("old")).await.unwrap();
        b.cached(mint("separate")).await.unwrap();
        a.cache.lock().await.as_mut().unwrap().expires_at = now() + 299;
        let (one, two) = tokio::join!(a.cached(mint("renewed")), a.cached(mint("other")));
        let current = one.unwrap();
        assert_ne!(current, "old");
        assert_eq!(current, two.unwrap());
        a.invalidate("old").await;
        assert_eq!(a.cached(mint("unused")).await.unwrap(), current);
        a.invalidate(&current).await;
        assert!(a.cached(async { anyhow::bail!("revoked") }).await.is_err());
        assert_eq!(b.cached(mint("unused")).await.unwrap(), "separate");
    }
    #[test]
    fn discovery_and_job_have_separate_permissions() {
        assert_eq!(
            scope(None).unwrap(),
            json!({"permissions":{"metadata":"read"}})
        );
        assert_eq!(
            scope(Some(("example/alpha", None))).unwrap()["repositories"],
            json!(["alpha"])
        );
        assert!(scope(Some(("example/alpha/beta", None))).is_err());
        let pinned = scope(Some(("example/alpha", Some(42)))).unwrap();
        assert_eq!(pinned["repository_ids"], json!([42]));
        assert!(pinned.get("repositories").is_none());
    }
    #[test]
    fn legacy_and_multiple_project_scope() {
        let mut selection:Selection=serde_json::from_value(json!({"app":{"id":1,"slug":"sample","owner":{"login":"example"}},"installation":2,"project":"example/alpha"})).unwrap();
        assert!(selection.scoped("example/alpha").is_ok());
        assert!(selection.scoped("example/beta").is_err());
        selection.additional.push("example/beta".into());
        assert!(selection.scoped("example/beta").is_err());
        selection.ids.insert("example/beta".into(), 9);
        selection.ids.insert("example/alpha".into(), 8);
        let beta = selection.scoped("example/beta").unwrap();
        assert_eq!(beta.ids.len(), 1);
        assert_eq!(beta.ids["example/beta"], 9);
    }
    #[test]
    fn signing_window_accounts_for_clock_skew() {
        assert_eq!(claims(42, 1000), json!({"iat":940,"exp":1540,"iss":"42"}));
    }
}
