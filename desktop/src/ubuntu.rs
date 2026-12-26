//! Export the bundled Ubuntu installer from the Mac application menu.
//! No dashboard input, user settings or pairing data enter the archive.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
};
use tauri::{AppHandle, Manager};

const ARCHIVE: &str = "gitterup-ubuntu.tar.gz";

/// Locate the bundled worker archive for this application. Return None for
/// builds without the package or when the resource directory is unavailable.
pub(super) fn bundled(app: &AppHandle) -> Option<PathBuf> {
    let path = app.path().resource_dir().ok()?.join(ARCHIVE);
    path.symlink_metadata().ok()?.is_file().then_some(path)
}

// Create a private staging folder beside the destination. Publish the complete
// file without overwriting an existing download, even on overlapping clicks.
fn save(source: &Path, downloads: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = downloads.join(format!(".gitterup-{stamp}"));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let staged = dir.join(ARCHIVE);
    let result = (|| {
        ensure!(fs::copy(source, &staged)? > 0, "Empty installer");
        for n in 1..=1000 {
            let name = if n == 1 {
                ARCHIVE.to_string()
            } else {
                format!("gitterup-ubuntu-{n}.tar.gz")
            };
            let dest = downloads.join(name);
            match fs::hard_link(&staged, &dest) {
                Ok(()) => return Ok(dest),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        bail!("Too many copies in Downloads")
    })();
    let _ = fs::remove_file(staged);
    let _ = fs::remove_dir(dir);
    result
}

/// Save the app's Ubuntu installer to Downloads and reveal the copy in Finder.
/// Show a local error if saving fails. The menu handler returns no result.
pub(super) fn export(app: &AppHandle) {
    let result = (|| {
        let source = bundled(app).context("Missing installer")?;
        let folder = dirs::download_dir().context("Missing Downloads folder")?;
        save(&source, &folder)
    })();
    match result {
        Ok(path) => {
            let _ = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
        }
        Err(_) => {
            let _=Command::new("/usr/bin/osascript").args(["-e",r#"display alert "Could not save the Ubuntu installer" message "Check free space and access to Downloads, then try again.""#]).spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_prior_downloads_and_leave_no_partial_file() {
        let folder = std::env::temp_dir().join(format!("gu-export-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let source = folder.join("bundled");
        assert!(save(&source, &folder).is_err());
        fs::write(&source, []).unwrap();
        assert!(save(&source, &folder).is_err());
        fs::write(&source, b"first").unwrap();
        let first = save(&source, &folder).unwrap();
        fs::write(&source, b"next").unwrap();
        let next = save(&source, &folder).unwrap();
        assert_eq!(fs::read(first).unwrap(), b"first");
        assert_eq!(fs::read(next).unwrap(), b"next");
        assert_eq!(folder.read_dir().unwrap().count(), 3);
        fs::remove_dir_all(folder).unwrap();
    }
}
