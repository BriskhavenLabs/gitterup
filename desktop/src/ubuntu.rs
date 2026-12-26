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

// Use a dedicated cache so exporting never needs access to personal folders.
// Publish a separate copy for Finder, keeping the signed app intact on moves.
fn save(source: &Path, folder: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    ensure!(source.metadata()?.len() > 0, "Empty installer");
    for n in 1..=1000 {
        let name = if n == 1 {
            ARCHIVE.to_owned()
        } else {
            format!("gitterup-ubuntu-{n}.tar.gz")
        };
        let dest = folder.join(name);
        let mut input = fs::File::open(source)?;
        let mut output = match fs::File::create_new(&dest) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                // Reuse an identical copy, never follow a link or overwrite edits.
                if dest.symlink_metadata()?.is_file()
                    && dest.metadata()?.len() == source.metadata()?.len()
                    && fs::read(&dest)? == fs::read(source)?
                {
                    return Ok(dest);
                }
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let result = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
        if let Err(e) = result {
            let _ = fs::remove_file(&dest);
            return Err(e.into());
        }
        return Ok(dest);
    }
    bail!("Too many previous copies")
}

/// Reveal the app's Ubuntu installer in Finder. Keep file access off the UI
/// thread and show a local error on failure. Returns immediately.
pub(super) fn export(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let source = bundled(&handle).context("Missing installer")?;
            let folder = handle.path().app_cache_dir()?.join("Ubuntu Installer");
            let path = save(&source, &folder)?;
            ensure!(
                Command::new("/usr/bin/open")
                    .arg("-R")
                    .arg(path)
                    .status()?
                    .success(),
                "Finder unavailable"
            );
            Ok(())
        })();
        if result.is_err() {
            let _=Command::new("/usr/bin/osascript")
                .args(["-e",r#"display alert "Could not show the Ubuntu installer" message "Check free disk space and try again.""#])
                .status();
        }
    });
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
        assert_eq!(first, save(&source, &folder).unwrap());
        fs::write(&source, b"next").unwrap();
        let next = save(&source, &folder).unwrap();
        assert_eq!(fs::read(first).unwrap(), b"first");
        assert_eq!(fs::read(next).unwrap(), b"next");
        assert_eq!(folder.read_dir().unwrap().count(), 3);
        fs::remove_dir_all(folder).unwrap();
    }
}
