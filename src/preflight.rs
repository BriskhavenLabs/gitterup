//! Inspect the worker host without creating a guest. Preparation is a separate explicit action.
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
    qemu: bool,
    firmware: bool,
    template: bool,
    issue: Option<String>,
}
impl Report {
    fn issue(&self) -> Option<&str> {
        let linux = matches!(self.system.as_str(), "Linux ARM64" | "Linux x64");
        if !linux && self.system != "Apple Silicon Mac" {
            Some("Use an Apple Silicon Mac or an ARM64 or x64 Linux host for this preview.")
        } else if linux && !self.virtualization {
            Some(
                "This account needs read and write access to /dev/kvm. Check virtualization and your kvm group membership, then sign in again.",
            )
        } else if linux && !self.qemu {
            Some("Install QEMU for your processor and qemu-img, then retry.")
        } else if self.system == "Linux x64" && !self.firmware {
            Some("Install ovmf and ipxe-qemu for Ubuntu x64, then retry.")
        } else if linux && !self.firmware {
            Some("Install qemu-efi-aarch64 and ipxe-qemu for Ubuntu ARM64, then retry.")
        } else if linux && !self.lima {
            Some("Install Lima for Linux and make limactl available on PATH.")
        } else if !self.virtualization {
            Some("Virtualization is unavailable. Try a Mac that can run virtual machines.")
        } else if self.cores < 4 || self.memory < 8 {
            Some("Choose a computer with at least four processor cores and 8 GiB of memory.")
        } else if self.free
            < if self.template {
                machine::RUN_GIB
            } else {
                machine::IMAGE_GIB
            }
        {
            Some(
                "Free space on the build drive and check again. Allow 24 GiB for setup and 15 GiB for later checks.",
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

fn linux_memory(info: &str) -> Result<u64> {
    let kib: u64 = info
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|s| s.split_ascii_whitespace().next())
        .context("Linux memory information is unavailable")?
        .parse()?;
    Ok(kib / 1024 / 1024)
}

async fn available(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .await
        .is_ok_and(|out| out.status.success())
}

async fn inspect() -> Result<Report> {
    let lima = available("limactl").await;
    let linux = cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    let x64 = cfg!(target_arch = "x86_64");
    let (cores, memory, virtualization) = if linux {
        (
            std::thread::available_parallelism()?.get() as u64,
            linux_memory(&std::fs::read_to_string("/proc/meminfo")?)?,
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/kvm")
                .is_ok(),
        )
    } else {
        (
            sysctl("hw.logicalcpu").await,
            sysctl("hw.memsize").await / GIB,
            sysctl("kern.hv_support").await == 1,
        )
    };
    let mut report = Report {
        system: if linux && x64 {
            "Linux x64".into()
        } else if linux {
            "Linux ARM64".into()
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "Apple Silicon Mac".into()
        } else {
            std::env::consts::OS.into()
        },
        cores,
        memory,
        free: machine::free_gib()?,
        virtualization,
        firmware: linux
            && Path::new("/usr/lib/ipxe/qemu/efi-virtio.rom").is_file()
            && Path::new(if x64 {
                "/usr/share/OVMF/OVMF_CODE_4M.fd"
            } else {
                "/usr/share/AAVMF/AAVMF_CODE.fd"
            })
            .is_file(),
        qemu: linux
            && available(if x64 {
                "qemu-system-x86_64"
            } else {
                "qemu-system-aarch64"
            })
            .await
            && available("qemu-img").await,
        lima,
        brew: Path::new("/opt/homebrew/bin/brew").is_file(),
        template: lima && machine::has_base().await?,
        issue: None,
    };
    let resolved = machine::storage_dir()?;
    report.issue = report.issue().map(String::from);
    if report.issue.is_none() && !fits_socket(&resolved) {
        report.issue=Some("The folder path for Lima is too long for a socket. Use a shorter home folder or Lima directory and retry.".into())
    }
    Ok(report)
}

/// Report hardware and prerequisites as JSON. With consent, install missing Lima through
/// Homebrew and test the build image. Return an error for failed setup or incomplete cleanup.
pub(crate) async fn run(root: &Path, prepare: bool) -> Result<()> {
    // An interrupted download can itself be the reason the drive is too full.
    if prepare {
        cleanup(root).await?;
    }
    let report = inspect().await?;
    if !prepare {
        let mut state = serde_json::to_value(&report)?;
        state["cleanupPending"] = root.join("setup-guest").try_exists()?.into();
        println!("{state}");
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
    prepare_image(root, false).await
}

/// Initialize a new base image using the installed Lima. The caller holds the
/// manager lock for root. Return a collision, provisioning or cleanup error.
pub(crate) async fn initialize(root: &Path) -> Result<()> {
    cleanup(root).await?;
    prepare_image(root, true).await
}

/// Finish interrupted setup in the locked data directory. Keep the record if
/// the name is invalid, removal fails or Lima cannot verify the guest is gone.
/// Return success when there is no guest left to clean up.
pub(crate) async fn cleanup(root: &Path) -> Result<()> {
    let marker = root.join("setup-guest");
    if !marker.try_exists()? {
        return Ok(());
    }
    ensure!(
        marker.symlink_metadata()?.is_file(),
        "Invalid setup record. Check the data directory."
    );
    let guest = std::fs::read_to_string(&marker)?;
    machine::dispose(&guest).await?;
    std::fs::remove_file(marker)?;
    Ok(())
}

// Both installation paths create a disposable staging guest first. Failed
// downloads must never occupy the base name and prevent the next attempt.
async fn prepare_image(root: &Path, new_only: bool) -> Result<()> {
    let marker = root.join("setup-guest");
    let exists = machine::has_base().await?;
    ensure!(
        !new_only || !exists,
        "An image already exists. It was left unchanged."
    );
    if !exists {
        let staging = reserve(&marker).await?;
        let result = machine::stage_image(&staging).await;
        machine::dispose(&staging)
            .await
            .context("Couldn’t clean up the download. Retry preparation.")?;
        std::fs::remove_file(&marker)?;
        result?;
    }
    let image = if new_only {
        "gitterup-base".to_owned()
    } else {
        crate::images::selected(root, "gitterup-base")?
    };
    machine::ready(&image).await?;
    let name = reserve(&marker).await?;
    let result = machine::prepare(&image, &name).await;
    machine::dispose(&name)
        .await
        .context("Could not remove the temporary test computer. Retry preparation.")?;
    std::fs::remove_file(marker)?;
    result.context("Could not verify the Linux image. Check Lima and retry.")?;
    Ok(())
}

/// Create a temporary guest identifier and persist it at marker. Return the
/// name or an error if the guest exists or the marker cannot be saved.
pub(crate) async fn reserve(marker: &Path) -> Result<String> {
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
    fn linux_requires_kvm_qemu_and_lima() {
        let mut report = Report {
            system: "Linux ARM64".into(),
            cores: 4,
            memory: linux_memory("MemTotal: 9437184 kB\nMemFree: 40 kB").unwrap(),
            free: 28,
            virtualization: false,
            lima: false,
            brew: false,
            qemu: false,
            firmware: false,
            template: false,
            issue: None,
        };
        report.system = "Linux x64".into();
        assert!(report.issue().unwrap().contains("/dev/kvm"));
        report.virtualization = true;
        report.qemu = true;
        assert!(report.issue().unwrap().contains("ovmf"));
        report.firmware = true;
        report.lima = true;
        assert_eq!(report.issue(), None);
        report.system = "Linux ARM64".into();
        report.virtualization = false;
        report.qemu = false;
        report.firmware = false;
        report.lima = false;
        assert_eq!(report.memory, 9);
        assert!(linux_memory("MemFree: 12 kB").is_err());
        assert!(report.issue().unwrap().contains("/dev/kvm"));
        report.virtualization = true;
        assert!(report.issue().unwrap().contains("QEMU"));
        report.qemu = true;
        assert!(report.issue().unwrap().contains("ipxe-qemu"));
        report.firmware = true;
        assert!(report.issue().unwrap().contains("Lima"));
        report.lima = true;
        assert_eq!(report.issue(), None);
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
            qemu: false,
            firmware: false,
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
