//! Replace a worker template without changing the guest of a running check.
//! Readers take one snapshot. Only a successful probe can publish a new one.
use crate::machine;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

const BASE: &str = "gitterup-base";
const FILE: &str = "worker-images.json";

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// Show the selected template, rollback target and verified update history.
    Status,
    /// Download and test a fresh Ubuntu image. Retain the prior template.
    Update,
    /// Test and switch back to the previous template for future jobs.
    Rollback,
}

#[derive(Serialize, Deserialize)]
struct Release {
    name: String,
    verified_at: u64,
    architecture: String,
    source: serde_json::Value,
    setup_sha256: String,
    runner_version: String,
    cpus: u8,
    memory_gib: u8,
    disk_gib: u8,
}
#[derive(Serialize, Deserialize)]
struct Registry {
    current: String,
    previous: Option<String>,
    releases: Vec<Release>,
}
impl Registry {
    fn read(root: &Path) -> Result<Self> {
        let bytes = match fs::read(root.join(FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    current: BASE.into(),
                    previous: None,
                    releases: vec![],
                });
            }
            Err(e) => return Err(e.into()),
        };
        let saved: Self =
            serde_json::from_slice(&bytes).context("Cannot read worker image history")?;
        for name in std::iter::once(&saved.current).chain(saved.previous.iter()) {
            ensure!(
                name == BASE
                    || (valid(name)
                        && saved
                            .releases
                            .iter()
                            .any(|r| r.name == *name && r.architecture == std::env::consts::ARCH)),
                "Unknown worker image. Check the local image history."
            );
        }
        Ok(saved)
    }
    fn publish(&mut self, root: &Path, next: String) -> Result<()> {
        self.previous = Some(std::mem::replace(&mut self.current, next));
        let tmp = root.join(format!("image-{}.tmp", uuid::Uuid::new_v4()));
        let mut file = fs::File::create_new(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        fs::rename(tmp, root.join(FILE))?;
        Ok(())
    }
}
fn valid(name: &str) -> bool {
    name.strip_prefix("gitterup-")
        .is_some_and(|id| id.len() == 14 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Return the current image for this data folder or the explicit custom template.
/// Reject damaged state instead of silently changing the image used by a job.
pub(crate) fn selected(root: &Path, configured: &str) -> Result<String> {
    if configured != BASE {
        return Ok(configured.into());
    }
    Ok(Registry::read(root)?.current)
}

/// Return the Ubuntu source and checksum for the native processor. The caller
/// rejects unsupported platforms before boot. This uses no network or file I/O.
pub(crate) fn source() -> serde_json::Value {
    let (arch, hash) = if cfg!(target_arch = "x86_64") {
        (
            "amd64",
            "04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94",
        )
    } else {
        (
            "arm64",
            "50e24e1fb79e89116e939d90aa7738f7af48c442fa1bc2510131e0b39c50348e",
        )
    };
    serde_json::json!({
        "location":format!("https://cloud-images.ubuntu.com/releases/noble/release-20261017/ubuntu-24.04-server-cloudimg-{arch}.img"),
        "arch":std::env::consts::ARCH,"digest":format!("sha256:{hash}"),"variant":"server"
    })
}

fn writer(root: &Path) -> Result<fs::File> {
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("images.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Another image change is running")?;
    Ok(lock)
}
async fn clean(marker: &Path) -> Result<()> {
    if marker.try_exists()? {
        machine::dispose(&fs::read_to_string(marker)?).await?;
        fs::remove_file(marker)?;
    }
    Ok(())
}

/// Manage this worker's image without using GitHub. Print status as JSON. Reject a stale expected selection.
/// Return lock, preparation, validation or storage errors before switching images.
pub(crate) async fn run(
    root: &Path,
    configured: &str,
    action: Action,
    expected: Option<(&str, Option<&str>)>,
) -> Result<()> {
    ensure!(
        configured == BASE,
        "Custom images are managed separately. Remove the image override first."
    );
    if matches!(action, Action::Status) {
        println!("{}", serde_json::to_string_pretty(&Registry::read(root)?)?);
        return Ok(());
    }
    let _permit = crate::service_permit(root)?;
    let _writer = writer(root)?;
    let mut saved = Registry::read(root)?;
    ensure!(
        expected.is_none_or(
            |(name, previous)| name == saved.current && previous == saved.previous.as_deref()
        ),
        "The selected image changed. Review it and try again."
    );
    let marker = root.join("image-probe");
    clean(&marker).await?;

    let next = match action {
        Action::Update => {
            machine::ready(&saved.current).await?;
            let next = format!(
                "gitterup-{}",
                &uuid::Uuid::new_v4().simple().to_string()[..14]
            );
            let staging = crate::preflight::reserve(&marker).await?;
            let built = machine::stage_image(&staging, &next).await;
            clean(&marker).await?;
            built?;
            next
        }
        Action::Rollback => saved
            .previous
            .clone()
            .context("There is no previous image yet.")?,
        Action::Status => unreachable!(),
    };
    machine::ready(&next).await?;
    let probe = crate::preflight::reserve(&marker).await?;
    let result = async {
        machine::prepare(&next, &probe).await?;
        machine::runner_version(&probe).await
    }
    .await;
    clean(&marker).await?;
    let version = result.context("The test machine failed. The selected image is unchanged.")?;
    if matches!(action, Action::Update) {
        saved.releases.push(Release {
            name: next.clone(),
            verified_at: crate::now(),
            architecture: std::env::consts::ARCH.into(),
            source: source(),
            setup_sha256: format!(
                "{:x}",
                Sha256::digest(include_bytes!("../images/ubuntu.sh"))
            ),
            runner_version: version,
            cpus: 3,
            memory_gib: 5,
            disk_gib: 36,
        });
    }
    saved.publish(root, next)?;
    println!(
        "Future checks will use {}. Running checks are unchanged.",
        saved.current
    );
    Ok(())
}

/// Read a short summary for a local dashboard. Return an error if the image
/// registry in the supplied directory cannot be read or validated.
pub(crate) fn summary(root: &Path) -> Result<serde_json::Value> {
    let saved = Registry::read(root)?;
    let date = |name: &str| {
        saved
            .releases
            .iter()
            .find(|release| release.name == name)
            .map(|r| r.verified_at)
    };
    Ok(
        serde_json::json!({"current":saved.current,"verified":date(&saved.current),"previous":saved.previous,
        "previousVerified":saved.previous.as_deref().and_then(date)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn switching_is_exclusive_and_rejects_stale_or_unknown_selections() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        assert_eq!(selected(&root, BASE).unwrap(), BASE);
        let lock = writer(&root).unwrap();
        assert!(writer(&root).is_err());
        drop(lock);
        assert!(
            run(&root, BASE, Action::Update, Some(("stale", None)))
                .await
                .is_err()
        );
        assert!(run(&root, BASE, Action::Rollback, None).await.is_err());
        assert!(!root.join(FILE).exists());
        fs::write(
            root.join(FILE),
            r#"{"current":"gu-unknown","previous":null,"releases":[]}"#,
        )
        .unwrap();
        assert!(selected(&root, BASE).is_err());
        assert_eq!(selected(&root, "custom").unwrap(), "custom");
        fs::remove_dir_all(root).unwrap();
    }
}
