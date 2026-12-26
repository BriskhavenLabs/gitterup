//! Private signing keys for the optional Compose installation.
//! Only the short-lived setup service has a writable key mount.
use anyhow::{Result, ensure};
use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

#[cfg(target_os = "linux")]
const DIRECTORY: &str = "/keys";

/// Check the selected storage mode and Docker marker. No arguments or errors.
#[cfg(target_os = "linux")]
pub(crate) fn enabled() -> bool {
    cfg!(target_os = "linux")
        && std::env::var("GITTERUP_APP_STORAGE").as_deref() == Ok("volume")
        && Path::new("/.dockerenv").is_file()
}

fn private_directory(dir: &Path) -> Result<()> {
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "Use a private key volume"
    );
    Ok(())
}

fn store(dir: &Path, id: u64, key: &[u8]) -> Result<()> {
    private_directory(dir)?;
    // Never overwrite another registration, even after a failed setup.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(format!("{id}.pem")))?;
    file.write_all(key)?;
    file.sync_all()?;
    Ok(())
}

fn read(dir: &Path, id: u64) -> Result<Vec<u8>> {
    private_directory(dir)?;
    let path = dir.join(format!("{id}.pem"));
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o077 == 0,
        "Expected a private signing key"
    );
    Ok(fs::read(path)?)
}

/// Store a new app's PEM key by ID. Fail outside Compose or on invalid keys,
/// existing registrations, unsafe file permissions or storage errors.
#[cfg(target_os = "linux")]
pub(crate) fn save(id: u64, key: &str) -> Result<()> {
    ensure!(enabled(), "Start the Compose setup service");
    jsonwebtoken::EncodingKey::from_rsa_pem(key.as_bytes())?;
    store(Path::new(DIRECTORY), id, key.as_bytes())
}

/// Read one app's key by ID. Fail outside Compose or on missing or unsafe files.
#[cfg(target_os = "linux")]
pub(crate) fn load(id: u64) -> Result<Vec<u8>> {
    ensure!(enabled(), "Start the Compose manager with the key volume");
    read(Path::new(DIRECTORY), id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_files_are_private_and_cannot_be_replaced() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        store(&dir, 1, b"example").unwrap();
        assert!(store(&dir, 1, b"another").is_err());
        assert_eq!(read(&dir, 1).unwrap(), b"example");
        assert!(read(&dir, 2).is_err());
        let path = dir.join("1.pem");
        std::os::unix::fs::symlink(&path, dir.join("2.pem")).unwrap();
        assert!(read(&dir, 2).is_err());
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read(&dir, 1).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(store(&dir, 3, b"example").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
