//! Inspect the Mac without creating a guest. Preparation is a separate explicit action.
use crate::machine;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::Path;
use tokio::process::Command;

const GIB: u64 = 1024 * 1024 * 1024;
#[derive(Serialize)]
struct Report {
    system: String,
    cores: u64,
    memory: u64,
    free: u64,
    virtualization: bool,
    lima: bool,
    brew: bool,
    template: bool,
    issue: Option<String>,
}
impl Report {
    fn issue(&self) -> Option<&str> {
        if self.system != "Apple Silicon Mac" {
            Some("Use an Apple Silicon Mac for this preview.")
        } else if !self.virtualization {
            Some("Virtualization is unavailable. Try a Mac that can run virtual machines.")
        } else if self.cores < 4 || self.memory < 8 {
            Some("Choose a Mac with at least four processor cores and 8 GiB of memory.")
        } else if self.free < if self.template { 15 } else { 24 } {
            Some(
                "Free up disk space and check again. Allow 24 GiB for setup and 15 GiB for later checks.",
            )
        } else if !self.lima && !self.brew {
            Some("Install Lima to run Linux on this Mac, then check again.")
        } else {
            None
        }
    }
}

async fn sysctl(name: &str) -> u64 {
    let Ok(out) = Command::new("/usr/sbin/sysctl")
        .args(["-n", name])
        .output()
        .await
    else {
        return 0;
    };
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

fn fits_socket(path: &Path) -> bool {
    // macOS reserves 104 bytes including the terminator. Lima appends a temporary suffix.
    path.join(machine::guest_name())
        .join("ssh.sock.1234567890123456")
        .as_os_str()
        .as_encoded_bytes()
        .len()
        < 104
}

async fn inspect() -> Result<Report> {
    let home = dirs::home_dir().context("Cannot locate the home folder")?;
    let lima = Command::new("limactl")
        .arg("--version")
        .output()
        .await
        .is_ok_and(|out| out.status.success());
    let mut report = Report {
        system: if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "Apple Silicon Mac".into()
        } else {
            std::env::consts::OS.into()
        },
        cores: sysctl("hw.logicalcpu").await,
        memory: sysctl("hw.memsize").await / GIB,
        free: fs2::available_space(&home)? / GIB,
        virtualization: sysctl("kern.hv_support").await == 1,
        lima,
        brew: Path::new("/opt/homebrew/bin/brew").is_file(),
        template: lima && machine::has_base().await?,
        issue: None,
    };
    let path = std::env::var_os("LIMA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".lima"));
    let resolved = path
        .canonicalize()
        .unwrap_or_else(|_| home.canonicalize().unwrap_or(home).join(".lima"));
    report.issue = report.issue().map(String::from);
    if report.issue.is_none() && !fits_socket(&resolved) {
        report.issue=Some("The folder path for Lima is too long for macOS. Use a shorter home folder or Lima directory and retry.".into())
    }
    Ok(report)
}

/// Report hardware and prerequisites as JSON. With consent, install missing Lima through
/// Homebrew and test the build image. Return an error for failed setup or incomplete cleanup.
pub(crate) async fn run(root: &Path, prepare: bool) -> Result<()> {
    let report = inspect().await?;
    if !prepare {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }
    if let Some(reason) = report.issue {
        anyhow::bail!(reason)
    }
    if !report.lima {
        let status = Command::new("/opt/homebrew/bin/brew")
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
            .args(["install", "lima"])
            .status()
            .await?;
        ensure!(
            status.success(),
            "Lima could not be installed. Check your connection and retry."
        );
    }
    let marker = root.join("setup-guest");
    if marker.try_exists()? {
        machine::dispose(&std::fs::read_to_string(&marker)?).await?;
        std::fs::remove_file(&marker)?;
    }
    if !machine::has_base().await? {
        let staging = reserve(&marker).await?;
        let result = machine::stage_image(&staging).await;
        machine::dispose(&staging)
            .await
            .context("Couldn’t clean up the download. Retry preparation.")?;
        std::fs::remove_file(&marker)?;
        result?;
    }
    machine::ready("gitterup-base").await?;
    let name = reserve(&marker).await?;
    let result = machine::prepare("gitterup-base", &name).await;
    machine::dispose(&name)
        .await
        .context("Could not remove the temporary test computer. Retry preparation.")?;
    std::fs::remove_file(marker)?;
    result.context("Could not verify the Linux image. Check Lima and retry.")?;
    Ok(())
}

async fn reserve(marker: &Path) -> Result<String> {
    let name = machine::guest_name();
    machine::available(&name).await?;
    use std::io::Write;
    let mut file = std::fs::File::create_new(marker)?;
    file.write_all(name.as_bytes())?;
    file.sync_all()?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_socket_path_bytes_before_download() {
        assert!(fits_socket(Path::new(&"a".repeat(53))));
        assert!(!fits_socket(Path::new(&"a".repeat(54))));
        assert!(!fits_socket(Path::new(&"é".repeat(27))));
    }
    #[test]
    fn prerequisites_distinguish_first_install_and_reuse() {
        let mut report = Report {
            system: "Apple Silicon Mac".into(),
            cores: 8,
            memory: 16,
            free: 20,
            virtualization: true,
            lima: true,
            brew: false,
            template: false,
            issue: None,
        };
        assert!(report.issue().is_some());
        report.template = true;
        assert!(report.issue().is_none());
        report.virtualization = false;
        assert!(report.issue().is_some());
        report.virtualization = true;
        report.lima = false;
        assert!(report.issue().is_some());
    }
}
