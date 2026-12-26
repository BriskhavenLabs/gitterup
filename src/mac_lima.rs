//! Private fallback for Apple Silicon Macs without Lima. Only explicit setup
//! may download it. Other commands use the same verified tool after restart.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

const DIRECTORY: &str = "lima-2.3.0";
const URL: &str =
    "https://github.com/lima-vm/lima/releases/download/v2.3.0/lima-2.3.0-Darwin-arm64.tar.gz";
const BYTES: usize = 50_317_981;
const ARCHIVE: &str = "b7af444bd8f91d3c307477e562f2cf3bd7595d62b9429185e4fa841563578cfc";
const EXECUTABLE: &str = "807fe2112a5524392153494f07b989eccd9f7c92bb45053966a2e83816631d3b";
static PRIVATE: OnceLock<PathBuf> = OnceLock::new();

fn verify(bytes: &[u8], expected: &str) -> Result<()> {
    ensure!(
        format!("{:x}", Sha256::digest(bytes)) == expected,
        "The Lima download did not match the expected checksum. Nothing was installed."
    );
    Ok(())
}

fn binary(folder: &Path) -> Result<PathBuf> {
    let file = folder.join("bin/limactl");
    ensure!(
        folder.symlink_metadata()?.is_dir()
            && folder.join("bin").symlink_metadata()?.is_dir()
            && file.symlink_metadata()?.is_file(),
        "Unexpected Lima installation layout."
    );
    verify(&fs::read(&file)?, EXECUTABLE)?;
    Ok(file)
}

/// Select the verified Lima executable for this data directory, if installed.
/// Return an error for a damaged copy or attempts to switch profiles mid-process.
pub(crate) fn select(root: &Path) -> Result<()> {
    let folder = root.join(DIRECTORY);
    if folder.try_exists()? {
        let file =
            binary(&folder).context("Could not verify GitterUp’s private Lima installation.")?;
        PRIVATE
            .set(file)
            .map_err(|_| anyhow::anyhow!("Lima is already configured."))?;
    }
    Ok(())
}

/// Return a command for the selected tool or the existing Lima on PATH.
/// No arguments, process launch or fallible operations.
pub(crate) fn command() -> Command {
    Command::new(
        PRIVATE
            .get()
            .map(PathBuf::as_path)
            .unwrap_or(Path::new("limactl")),
    )
}

async fn download() -> Result<Vec<u8>> {
    let mut response = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(300))
        .build()?
        .get(URL)
        .send()
        .await?
        .error_for_status()?;
    let mut data = Vec::with_capacity(BYTES);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            chunk.len() <= BYTES - data.len(),
            "Unexpected Lima download size."
        );
        data.extend_from_slice(&chunk);
    }
    verify(&data, ARCHIVE)?;
    Ok(data)
}

async fn unpack(data: &[u8], stage: &Path) -> Result<()> {
    let mut tar = Command::new("/usr/bin/tar")
        .args(["-xzf", "-", "-C"])
        .arg(stage)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    tar.stdin
        .take()
        .context("Missing archive input")?
        .write_all(data)
        .await?;
    ensure!(tar.wait().await?.success(), "Could not unpack Lima.");
    let executable = binary(stage)?;
    let result = Command::new(executable)
        .arg("--version")
        .env_clear()
        .env("HOME", stage.canonicalize()?)
        .output()
        .await?;
    ensure!(
        result.status.success() && result.stdout.starts_with(b"limactl version 2.3.0"),
        "Lima did not start."
    );
    Ok(())
}

/// Install a pinned copy under root while the caller holds the manager lock.
/// Fail without replacing existing tools on download, integrity or disk errors.
pub(crate) async fn install(root: &Path) -> Result<()> {
    let destination = root.join(DIRECTORY);
    ensure!(
        !destination.try_exists()?,
        "The existing Lima installation could not start. Check the installation and retry."
    );
    let data = download()
        .await
        .context("Could not download and verify Lima. Check your connection and retry.")?;
    let stage = root.join(format!("lima-install-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&stage)?;
    let result = unpack(&data, &stage)
        .await
        .and_then(|()| Ok(fs::rename(&stage, &destination)?));
    if result.is_err() {
        fs::remove_dir_all(&stage).context("Could not remove the incomplete Lima installation.")?;
    }
    result.context("Could not install Lima. Check free space and retry.")?;
    select(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_changed_archive_and_untrusted_executable() {
        assert!(verify(b"incomplete", ARCHIVE).is_err());
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let bin = root.join(DIRECTORY).join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("limactl"), b"untrusted").unwrap();
        assert!(select(&root).is_err());
        assert!(PRIVATE.get().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
