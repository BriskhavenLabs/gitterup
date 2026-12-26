//! Identify the services that started a check, separately from the code being tested.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::File, io, sync::OnceLock};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Build {
    version: String,
    os: String,
    arch: String,
    sha256: String,
}

static RUNNING: OnceLock<Option<Build>> = OnceLock::new();

fn measure() -> io::Result<Build> {
    let mut executable = File::open(std::env::current_exe()?)?;
    let mut digest = Sha256::new();
    io::copy(&mut executable, &mut digest)?;
    Ok(Build {
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        sha256: format!("{:x}", digest.finalize()),
    })
}

/// Capture the service executable once on startup, before any assignment.
/// Takes no arguments and returns nothing. A read error leaves the build unknown.
pub(crate) fn capture() {
    RUNNING.get_or_init(|| measure().ok());
}

/// Return a copy of the startup measurement, or None when unavailable.
/// Takes no arguments. Never reopens a path that an update may have replaced.
pub(crate) fn current() -> Option<Build> {
    RUNNING.get().cloned().flatten()
}

impl Build {
    /// Check a peer's reported fields before saving or displaying them.
    /// Return false for malformed labels or digests. Does not verify the peer's software.
    pub(crate) fn valid(&self) -> bool {
        !self.version.is_empty()
            && self.version.len() <= 64
            && self
                .version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c))
            && matches!(self.os.as_str(), "linux" | "macos" | "windows")
            && matches!(self.arch.as_str(), "aarch64" | "x86_64")
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|c| c.is_ascii_hexdigit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unexpected_build_metadata() {
        let mut build = Build {
            version: "0.1.0-dev".into(),
            os: "linux".into(),
            arch: "aarch64".into(),
            sha256: "a".repeat(64),
        };
        assert!(build.valid());
        build.version = "example\nother".into();
        assert!(!build.valid());
        build.version = "1.0".into();
        build.sha256 = "short".into();
        assert!(!build.valid());
    }
}
