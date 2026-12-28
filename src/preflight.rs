//! Inspect the worker host without creating a guest. Preparation is a separate explicit action.
use crate::machine;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::Path;
use tokio::process::Command;

const GIB: u64 = 1024 * 1024 * 1024;
const MACOS_MIN_RAM_GIB: u64 = 16;
const MACOS_MIN_MAJOR: u64 = 15;

#[derive(Serialize)]
struct Report {
    system: String,
    cores: u64,
    memory: u64,
    free: u64,
    virtualization: bool,
    lima: bool,
    qemu: bool,
    firmware: bool,
    template: bool,
    macos_qualified: bool,
    macos_ready: bool,
    macos_reason: Option<String>,
    issue: Option<String>,
}
impl Report {
    /// Evaluate whether this machine qualifies for disposable macOS ARM64 Tart VMs
    /// and populate `macos_qualified`, `macos_ready`, and `macos_reason`. No I/O or errors.
    fn apply_macos_qualification(&mut self, macos_major: u64, macos_ready: bool) {
        self.macos_ready = macos_ready;
        let reason = if self.system != "Apple Silicon Mac" {
            Some("macOS builds require an Apple Silicon Mac.".into())
        } else if !self.virtualization {
            Some("Virtualization is unavailable on this Mac.".into())
        } else if macos_major > 0 && macos_major < MACOS_MIN_MAJOR {
            Some(format!(
                "macOS builds require macOS {MACOS_MIN_MAJOR} or later (macOS {macos_major} detected)."
            ))
        } else if self.memory < MACOS_MIN_RAM_GIB {
            Some(format!(
                "Needs at least {MACOS_MIN_RAM_GIB} GiB of memory for macOS builds ({} GiB available).",
                self.memory
            ))
        } else {
            let required_gib = if macos_ready {
                machine::RUN_GIB
            } else {
                machine::MACOS_SETUP_GIB
            };
            if self.free < required_gib {
                Some(if macos_ready {
                    format!(
                        "Needs at least {required_gib} GiB free disk space to run macOS builds ({} GiB available).",
                        self.free
                    )
                } else {
                    format!(
                        "Needs at least {required_gib} GiB free disk space to set up macOS builds ({} GiB available).",
                        self.free
                    )
                })
            } else {
                None
            }
        };
        self.macos_qualified = reason.is_none();
        self.macos_reason = reason;
    }
    fn issue(&self) -> Option<&str> {
        let linux = matches!(self.system.as_str(), "Linux ARM64" | "Linux x64");
        let windows = self.system == "Windows x64";
        if !linux && !windows && self.system != "Apple Silicon Mac" {
            Some("Use an Apple Silicon Mac, an ARM64 or x64 Linux host, or a Windows x64 Hyper-V host.")
        } else if windows && !self.virtualization {
            Some("Enable Hyper-V and the Hyper-V PowerShell module, then reboot and retry.")
        } else if windows {
            self.resources_issue()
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
        } else {
            self.resources_issue()
        }
    }

    fn minimum_disk(&self) -> u64 {
        if self.template {
            machine::RUN_GIB
        } else {
            machine::IMAGE_GIB
        }
    }

    fn resources_issue(&self) -> Option<&str> {
        if self.cores < 4 || self.memory < 8 {
            Some("Choose a computer with at least four processor cores and 8 GiB of memory.")
        } else if self.free < self.minimum_disk() {
            Some(
                "Free space on the build drive and check again. Allow 24 GiB for setup and 15 GiB for later checks.",
            )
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

#[cfg(target_os = "macos")]
async fn macos_major_version() -> u64 {
    let Ok(out) = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .await
    else {
        return 0;
    };
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .split('.')
        .next()
        .and_then(|major| major.parse::<u64>().ok())
        .unwrap_or(0)
}

#[cfg(not(target_os = "macos"))]
async fn macos_major_version() -> u64 {
    0
}

/// Fast, non-blocking macOS qualification snapshot for the live dashboard.
/// Caches immutable host specs (RAM, virtualization, macOS major version) once
/// and reads only live free disk space + `gitterup-macos-base` presence.
pub(crate) fn macos_qualification_fast() -> (bool, bool, Option<String>) {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return (
            false,
            false,
            Some("macOS builds require an Apple Silicon Mac.".into()),
        );
    }
    static HOST_SPECS: std::sync::OnceLock<(u64, bool, u64)> = std::sync::OnceLock::new();
    let &(mem_gib, hv, major) = HOST_SPECS.get_or_init(|| {
        let sysctl_u64 = |name: &str| {
            std::process::Command::new("/usr/sbin/sysctl")
                .args(["-n", name])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok())
                .unwrap_or(0)
        };
        let major = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .split('.')
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
            })
            .unwrap_or(0);
        (
            sysctl_u64("hw.memsize") / GIB,
            sysctl_u64("kern.hv_support") == 1,
            major,
        )
    });
    let mut report = Report {
        system: "Apple Silicon Mac".into(),
        cores: std::thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(0),
        memory: mem_gib,
        free: machine::free_gib().unwrap_or(0),
        virtualization: hv,
        lima: false,
        qemu: false,
        firmware: false,
        template: false,
        macos_qualified: false,
        macos_ready: false,
        macos_reason: None,
        issue: None,
    };
    let ready = machine::has_macos_base_fast();
    report.apply_macos_qualification(major, ready);
    (report.macos_qualified, report.macos_ready, report.macos_reason)
}

#[cfg(target_os = "windows")]
async fn windows_memory() -> Result<u64> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    for shell in ["pwsh", "powershell.exe"] {
        let Ok(out) = Command::new(shell)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ])
            .output()
            .await
        else {
            continue;
        };
        if out.status.success()
            && let Ok(bytes) = String::from_utf8_lossy(&out.stdout).trim().parse::<u64>()
        {
            return Ok(bytes / GIB);
        }
    }
    anyhow::bail!("Windows memory information is unavailable")
}

#[cfg(target_os = "windows")]
async fn windows_hyperv_available() -> bool {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    for shell in ["pwsh", "powershell.exe"] {
        if Command::new(shell)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "if (Get-Command Get-VM -ErrorAction SilentlyContinue) { exit 0 } else { exit 1 }",
            ])
            .status()
            .await
            .is_ok_and(|status| status.success())
        {
            return true;
        }
    }
    false
}

// Do not launch Lima or QEMU here. New users can check capacity before
// deciding whether to download either tool or grant virtualization access.
async fn hardware() -> Result<Report> {
    let linux = cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    let windows = cfg!(target_os = "windows");
    let x64 = cfg!(target_arch = "x86_64");
    let (cores, memory) = if linux {
        (
            std::thread::available_parallelism()?.get() as u64,
            linux_memory(&std::fs::read_to_string("/proc/meminfo")?)?,
        )
    } else if windows {
        #[cfg(target_os = "windows")]
        let mem = windows_memory().await?;
        #[cfg(not(target_os = "windows"))]
        let mem = 0;
        (std::thread::available_parallelism()?.get() as u64, mem)
    } else {
        (
            sysctl("hw.logicalcpu").await,
            sysctl("hw.memsize").await / GIB,
        )
    };
    Ok(Report {
        system: if linux && x64 {
            "Linux x64".into()
        } else if linux {
            "Linux ARM64".into()
        } else if windows && x64 {
            "Windows x64".into()
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "Apple Silicon Mac".into()
        } else {
            std::env::consts::OS.into()
        },
        cores,
        memory,
        free: machine::free_gib()?,
        virtualization: false,
        firmware: false,
        qemu: false,
        lima: false,
        template: false,
        macos_qualified: false,
        macos_ready: false,
        macos_reason: None,
        issue: None,
    })
}

/// Print the detected resources and minimums without modifying the account.
/// No arguments. Return an error for insufficient capacity or inaccessible
/// storage. The installer still verifies any saved image during preparation.
pub(crate) async fn resources() -> Result<()> {
    let mut report = hardware().await?;
    let resolved = machine::storage_dir()?;
    report.template = if cfg!(target_os = "windows") {
        machine::has_base().await.unwrap_or(false)
    } else {
        resolved.join("gitterup-base/lima.yaml").is_file()
    };
    println!(
        "{} · {} cores · {} GiB usable memory · {} GiB free on the build drive",
        report.system, report.cores, report.memory, report.free
    );
    println!(
        "Required · 4 cores · 8 GiB usable memory · {} GiB free",
        report.minimum_disk()
    );
    if let Some(reason) = report.resources_issue() {
        if report.free < report.minimum_disk() {
            println!(
                "Free at least {} more GiB on the build drive.",
                report.minimum_disk() - report.free
            );
        }
        anyhow::bail!("{reason}");
    }
    if !cfg!(target_os = "windows") {
        ensure!(
            fits_socket(&resolved),
            "The folder path for Lima is too long. Use a shorter home folder or Lima directory."
        );
    }
    Ok(())
}

async fn inspect() -> Result<Report> {
    let mut report = hardware().await?;
    let linux = cfg!(target_os = "linux");
    let windows = cfg!(target_os = "windows");
    let x64 = cfg!(target_arch = "x86_64");
    report.virtualization = if linux {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/kvm")
            .is_ok()
    } else if windows {
        #[cfg(target_os = "windows")]
        {
            windows_hyperv_available().await
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    } else {
        sysctl("kern.hv_support").await == 1
    };
    #[cfg(not(target_os = "windows"))]
    let lima = machine::lima()
        .arg("--version")
        .status()
        .await
        .is_ok_and(|status| status.success());
    #[cfg(target_os = "windows")]
    let lima = false;
    report.firmware = linux
        && Path::new("/usr/lib/ipxe/qemu/efi-virtio.rom").is_file()
        && Path::new(if x64 {
            "/usr/share/OVMF/OVMF_CODE_4M.fd"
        } else {
            "/usr/share/AAVMF/AAVMF_CODE.fd"
        })
        .is_file();
    report.qemu = linux
        && available(if x64 {
            "qemu-system-x86_64"
        } else {
            "qemu-system-aarch64"
        })
        .await
        && available("qemu-img").await;
    report.lima = lima;
    report.template = if windows {
        report.virtualization && machine::has_base().await?
    } else {
        lima && machine::has_base().await?
    };
    let macos_major = macos_major_version().await;
    let macos_ready = machine::macos_base_ready().await;
    report.apply_macos_qualification(macos_major, macos_ready);
    let resolved = machine::storage_dir()?;
    report.issue = report.issue().map(String::from);
    if !windows && report.issue.is_none() && !fits_socket(&resolved) {
        report.issue=Some("The folder path for Lima is too long for a socket. Use a shorter home folder or Lima directory and retry.".into())
    }
    Ok(report)
}

/// Idempotently verify macOS qualification and prepare the sealed macOS ARM64 base VM
/// using the embedded script so desktop apps never depend on a repository checkout.
pub(crate) async fn prepare_macos(force: bool) -> Result<()> {
    let report = inspect().await?;
    if !force && report.macos_ready && report.macos_qualified {
        eprintln!("macOS build computer is already ready.");
        return Ok(());
    }
    if !report.macos_qualified
        && let Some(reason) = report.macos_reason
    {
        anyhow::bail!("{reason}");
    }
    machine::prepare_macos(force).await
}

/// Report hardware and prerequisites as JSON. With consent, install a private copy of Lima on
/// Apple Silicon when missing and test the build image. Return an error for failed setup or incomplete cleanup.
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
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if !report.lima {
        eprintln!("Downloading and verifying Lima…");
        crate::mac_lima::install(root).await?;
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
    let result = machine::verify_image(&image, &name).await;
    eprintln!("Removing the temporary computer…");
    machine::dispose(&name)
        .await
        .context("Could not remove the temporary test computer. Retry preparation.")?;
    std::fs::remove_file(marker)?;
    result.context("The local build test failed. Try again or build a fresh Linux image.")?;
    eprintln!("Sample build passed. Temporary computer removed.");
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
            qemu: false,
            firmware: false,
            template: false,
            macos_qualified: false,
            macos_ready: false,
            macos_reason: None,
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
        report.qemu = false;
        report.lima = false;
        report.virtualization = false;
        // Capacity must be checked even before QEMU, Lima or account permissions exist.
        for (cores, memory, free, saved, ready) in [
            (3, 8, 24, false, false),
            (4, 7, 24, false, false),
            (4, 8, 23, false, false),
            (4, 8, 24, false, true),
            (4, 8, 14, true, false),
            (4, 8, 15, true, true),
        ] {
            report.cores = cores;
            report.memory = memory;
            report.free = free;
            report.template = saved;
            assert_eq!(report.resources_issue().is_none(), ready);
        }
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
            qemu: false,
            firmware: false,
            template: false,
            macos_qualified: false,
            macos_ready: false,
            macos_reason: None,
            issue: None,
        };
        assert!(report.issue().is_some());
        report.template = true;
        assert!(report.issue().is_none());
        report.virtualization = false;
        assert!(report.issue().is_some());
        report.virtualization = true;
        report.lima = false;
        report.template = false;
        report.free = 24;
        assert!(report.issue().is_none());
    }

    #[test]
    fn macos_qualification_checks_disk_ram_and_version() {
        let mut report = Report {
            system: "Apple Silicon Mac".into(),
            cores: 10,
            memory: 32,
            free: 21,
            virtualization: true,
            lima: true,
            qemu: false,
            firmware: false,
            template: true,
            macos_qualified: false,
            macos_ready: false,
            macos_reason: None,
            issue: None,
        };
        report.apply_macos_qualification(26, false);
        assert!(!report.macos_qualified);
        assert!(report.macos_reason.as_deref().unwrap().contains("50 GiB"));
        assert!(report.macos_reason.as_deref().unwrap().contains("21 GiB"));

        report.apply_macos_qualification(26, true);
        assert!(report.macos_qualified);
        assert!(report.macos_ready);
        assert!(report.macos_reason.is_none());

        report.free = 120;
        report.memory = 8;
        report.apply_macos_qualification(26, false);
        assert!(!report.macos_qualified);
        assert!(report.macos_reason.as_deref().unwrap().contains("16 GiB"));

        report.memory = 16;
        report.apply_macos_qualification(14, false);
        assert!(!report.macos_qualified);
        assert!(report.macos_reason.as_deref().unwrap().contains("macOS 15"));

        report.apply_macos_qualification(15, false);
        assert!(report.macos_qualified);
        assert!(report.macos_reason.is_none());
    }

    #[test]
    fn windows_x64_requires_hyper_v_and_minimum_resources() {
        let mut report = Report {
            system: "Windows x64".into(),
            cores: 8,
            memory: 16,
            free: 40,
            virtualization: false,
            lima: false,
            qemu: false,
            firmware: false,
            template: true,
            macos_qualified: false,
            macos_ready: false,
            macos_reason: None,
            issue: None,
        };
        assert!(report.issue().unwrap().contains("Hyper-V"));
        report.virtualization = true;
        assert_eq!(report.issue(), None);
        report.cores = 2;
        assert!(report.issue().unwrap().contains("four processor cores"));
    }
}
