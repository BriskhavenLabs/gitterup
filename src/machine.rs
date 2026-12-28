//! Disposable build guests. Uses Lima on macOS/Linux and Hyper-V via PowerShell 7 on Windows.
//! Commands never run through a shell on the host.
use anyhow::{Context, Result, ensure};
use std::process::Stdio;
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    time::{Duration, timeout},
};

/// Minimum whole GiB available to clone and run a guest.
pub(crate) const RUN_GIB: u64 = 15;
/// Minimum whole GiB available to install a new template.
pub(crate) const IMAGE_GIB: u64 = 24;
/// Minimum whole GiB available to download and seal the macOS base VM.
pub(crate) const MACOS_SETUP_GIB: u64 = 50;
/// Default local Tart base VM name for Apple Silicon macOS guests.
pub(crate) const MACOS_BASE_IMAGE: &str = "gitterup-macos-base";

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const EMBEDDED_MACOS_PREPARE_SH: &str = include_str!("../macos/prepare-base.sh");

/// Fast filesystem check for whether this host has Tart and `gitterup-macos-base` ready.
/// Used for synchronous capacity heartbeats and dashboard snapshots without spawning a subprocess.
pub(crate) fn has_macos_base_fast() -> bool {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        macos_tart::has_base_fast()
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        false
    }
}

/// Verify via Tart CLI that the sealed macOS base image exists and is stopped.
/// Returns `false` cleanly on non-Apple-Silicon hosts or when Tart is not installed.
pub(crate) async fn macos_base_ready() -> bool {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        macos_tart::base_stopped().await
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        false
    }
}

/// Run the embedded idempotent macOS base image builder on Apple Silicon Macs,
/// streaming progress lines to stderr so desktop UIs can display live status
/// without requiring a repository checkout or separate script.
pub(crate) async fn prepare_macos(force: bool) -> Result<()> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!("gitterup-prepare-macos-{}.sh", uuid::Uuid::new_v4()));
        {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o700)
                .open(&path)
                .context("Could not stage macOS setup script")?;
            use std::io::Write;
            file.write_all(EMBEDDED_MACOS_PREPARE_SH.as_bytes())?;
            file.sync_all()?;
        }
        let mut cmd = Command::new("/usr/bin/env");
        cmd.arg("bash")
            .arg(&path)
            .kill_on_drop(true)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if force {
            cmd.arg("--force");
        }
        let status = cmd.status().await;
        let _ = std::fs::remove_file(&path);
        let status = status.context("Could not start macOS base image setup")?;
        ensure!(
            status.success(),
            "macOS base image setup did not finish. Check disk space and your internet connection, then retry."
        );
        Ok(())
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = force;
        anyhow::bail!("macOS base image setup requires an Apple Silicon Mac.")
    }
}

/// Dispatch a readiness check to the backend for the requested guest operating system.
pub(crate) async fn ready_for(os: crate::link::GuestOs, image: &str) -> Result<()> {
    match os {
        crate::link::GuestOs::Linux => {
            #[cfg(not(target_os = "windows"))]
            {
                ready(image).await
            }
            #[cfg(target_os = "windows")]
            {
                let _ = image;
                anyhow::bail!("Linux guests are not supported on Windows workers.")
            }
        }
        crate::link::GuestOs::Windows => {
            #[cfg(target_os = "windows")]
            {
                ready(image).await
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = image;
                anyhow::bail!("Windows guests require a Windows Hyper-V worker.")
            }
        }
        crate::link::GuestOs::Macos => {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                macos_tart::ready(image).await
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            {
                let _ = image;
                anyhow::bail!("macOS ARM64 guests require an Apple Silicon Mac.")
            }
        }
    }
}

/// Dispatch disposable guest creation to the backend for the requested guest operating system.
pub(crate) async fn prepare_for(os: crate::link::GuestOs, image: &str, name: &str) -> Result<()> {
    match os {
        crate::link::GuestOs::Linux => {
            #[cfg(not(target_os = "windows"))]
            {
                prepare(image, name).await
            }
            #[cfg(target_os = "windows")]
            {
                let _ = (image, name);
                anyhow::bail!("Linux guests are not supported on Windows workers.")
            }
        }
        crate::link::GuestOs::Windows => {
            #[cfg(target_os = "windows")]
            {
                prepare(image, name).await
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = (image, name);
                anyhow::bail!("Windows guests require a Windows Hyper-V worker.")
            }
        }
        crate::link::GuestOs::Macos => {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                macos_tart::prepare(image, name).await
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            {
                let _ = (image, name);
                anyhow::bail!("macOS ARM64 guests require an Apple Silicon Mac.")
            }
        }
    }
}

/// Dispatch single-use JIT runner launch to the backend for the requested guest operating system.
pub(crate) async fn listen_for(
    os: crate::link::GuestOs,
    name: &str,
    credential: String,
) -> Result<Child> {
    match os {
        crate::link::GuestOs::Linux => {
            #[cfg(not(target_os = "windows"))]
            {
                listen(name, credential).await
            }
            #[cfg(target_os = "windows")]
            {
                let _ = (name, credential);
                anyhow::bail!("Linux guests are not supported on Windows workers.")
            }
        }
        crate::link::GuestOs::Windows => {
            #[cfg(target_os = "windows")]
            {
                listen(name, credential).await
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = (name, credential);
                anyhow::bail!("Windows guests require a Windows Hyper-V worker.")
            }
        }
        crate::link::GuestOs::Macos => {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                macos_tart::listen(name, credential).await
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            {
                let _ = (name, credential);
                anyhow::bail!("macOS ARM64 guests require an Apple Silicon Mac.")
            }
        }
    }
}

/// Generate a compact guest name usable on both Lima sockets and Hyper-V VMs. No arguments or errors.
pub(crate) fn guest_name() -> String {
    let id = uuid::Uuid::new_v4();
    let suffix = data_encoding::BASE32_NOPAD.encode(&id.as_bytes()[..12]);
    format!("gu-{}", suffix.to_ascii_lowercase())
}

/// Check a generated guest name before using it in a path or VM name. No I/O or errors.
pub(crate) fn valid(name: &str) -> bool {
    name.strip_prefix("gu-").is_some_and(|id| match id.len() {
        24 => id.bytes().all(|b| b.is_ascii_hexdigit()),
        20 => id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)),
        _ => false,
    })
}

/// Return whole GiB free on the build drive. Propagate storage and measurement errors.
pub(crate) fn free_gib() -> Result<u64> {
    let mut path = storage_dir()?;
    while !path.try_exists()? {
        ensure!(path.pop(), "Cannot locate the build drive");
    }
    Ok(fs2::available_space(path)? / (1024 * 1024 * 1024))
}

#[cfg(not(target_os = "windows"))]
/// Build a Lima command with GitHub credentials removed and output hidden.
/// No arguments or errors. The caller supplies the action before launch.
pub(crate) fn lima() -> Command {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut cmd = crate::mac_lima::command();
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let mut cmd = Command::new("limactl");
    cmd.kill_on_drop(true)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

#[cfg(not(target_os = "windows"))]
/// Look up the exact Lima instance name without starting it. Return false
/// if absent, or an error if inventory fails or times out.
async fn lima_exists(name: &str) -> Result<bool> {
    let out = timeout(
        Duration::from_secs(20),
        lima()
            .args(["list", "--format", "{{.Name}}"])
            .stdout(Stdio::piped())
            .output(),
    )
    .await??;
    ensure!(out.status.success(), "Could not check local machines");
    Ok(String::from_utf8(out.stdout)?
        .lines()
        .any(|row| row == name))
}

#[cfg(not(target_os = "windows"))]
/// Look up an exact guest name across Lima (and Tart on macOS) without starting it.
/// Return false if absent, or an error if inventory fails or times out.
pub(crate) async fn exists(name: &str) -> Result<bool> {
    #[cfg(target_os = "macos")]
    if macos_tart::exists(name).await? {
        return Ok(true);
    }
    lima_exists(name).await
}

#[cfg(not(target_os = "windows"))]
/// Report whether the default template exists. Return Lima inspection failures.
pub(crate) async fn has_base() -> Result<bool> {
    lima_exists("gitterup-base").await
}

#[cfg(not(target_os = "windows"))]
/// Locate Lima storage, resolving existing parent directories even before setup.
/// Return an error for inaccessible paths, broken links or non-directories.
pub(crate) fn storage_dir() -> Result<std::path::PathBuf> {
    let mut path = match std::env::var_os("LIMA_HOME").filter(|p| !p.is_empty()) {
        Some(dir) => std::env::current_dir()?.join(dir),
        None => dirs::home_dir()
            .context("Home directory unavailable")?
            .join(".lima"),
    };
    let mut missing = Vec::new();
    while let Err(e) = path.symlink_metadata() {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e.into());
        }
        missing.push(
            path.file_name()
                .context("Invalid Lima storage path")?
                .to_owned(),
        );
        path.pop();
    }
    let mut resolved = path.canonicalize()?;
    ensure!(resolved.is_dir(), "Lima storage must be a directory");
    resolved.extend(missing.into_iter().rev());
    Ok(resolved)
}

#[cfg(not(target_os = "windows"))]
/// Check image presence and basic host requirements before attempting to clone.
pub(crate) async fn ready(image: &str) -> Result<()> {
    ensure!(
        !image.is_empty()
            && !image.starts_with('-')
            && image
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid image name"
    );
    ensure!(
        lima_exists(image)
            .await
            .context("Install Lima to manage build computers")?,
        "The prepared Linux image is missing"
    );
    let free = free_gib()?;
    ensure!(
        free >= RUN_GIB,
        "Free at least 15 GiB on the build drive before starting. Currently {free} GiB free."
    );
    Ok(())
}

#[cfg(not(target_os = "windows"))]
/// Verify a new guest name is safe and unused. Return an error on any collision.
pub(crate) async fn available(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !exists(name).await?,
        "Machine name unavailable"
    );
    Ok(())
}

#[cfg(not(target_os = "windows"))]
/// Start a fresh guest from a trusted, prepared template and verify isolation before registration.
pub(crate) async fn prepare(image: &str, name: &str) -> Result<()> {
    ensure!(
        valid(name) && !exists(name).await?,
        "Machine name unavailable"
    );
    let start = timeout(
        Duration::from_secs(160),
        lima().args(["clone", "--start", image, name]).status(),
    )
    .await??;
    ensure!(start.success(), "Could not start a fresh Linux computer");
    let status=timeout(Duration::from_secs(30),lima().args(["shell","--workdir=/",name,"sudo","bash","-ec",
        &format!("systemctl is-active --quiet nftables; nft list table inet build >/dev/null; test ! -d /Users; test ! -S /var/run/docker.sock; test -x /home/job/actions/bin/Runner.Listener; test $(uname -m) = {}; ! sudo -u job sudo -n true 2>/dev/null || exit 1", std::env::consts::ARCH)]).status()).await??;
    ensure!(status.success(), "Machine isolation check failed");
    Ok(())
}

#[cfg(not(target_os = "windows"))]
/// Start a disposable copy of image named guest and verify the local build
/// tools under the normal job account. Return the runner version or a startup,
/// isolation, compilation or listener error. The caller must remove the guest.
pub(crate) async fn verify_image(image: &str, guest: &str) -> Result<String> {
    eprintln!("Starting a temporary computer…");
    prepare(image, guest).await?;
    eprintln!("Running the sample build…");
    let status = timeout(
        Duration::from_secs(30),
        lima()
            .args([
                "shell",
                "--workdir=/",
                guest,
                "sudo",
                "-u",
                "job",
                "-H",
                "bash",
                "-ec",
                r#"set -u
test "$(id -u)" != 0
test ! -e "$HOME/.gitterup-previous-job"
cd "$(mktemp -d)"
printf '%s\n' '#include <stdio.h>' 'int main(void) { puts("Ready"); }' > hello.c
cc -Wall -Werror hello.c -o hello
test "$(./hello)" = Ready"#,
            ])
            .status(),
    )
    .await
    .context("The sample build timed out.")??;
    ensure!(
        status.success(),
        "The sample program could not be built and run."
    );
    runner_version(guest).await
}

#[cfg(not(target_os = "windows"))]
/// Run the listener version command as the unprivileged job account on a
/// verified probe. Return its version or fail on a timeout or invalid output.
pub(crate) async fn runner_version(name: &str) -> Result<String> {
    let output = timeout(
        Duration::from_secs(30),
        lima()
            .args([
                "shell",
                "--workdir=/",
                name,
                "sudo",
                "-u",
                "job",
                "-H",
                "/home/job/actions/bin/Runner.Listener",
                "--version",
            ])
            .stdout(Stdio::piped())
            .output(),
    )
    .await??;
    let version = String::from_utf8(output.stdout)?.trim().to_owned();
    ensure!(
        output.status.success()
            && version.split('.').count() == 3
            && version.split('.').all(|n| n.parse::<u32>().is_ok()),
        "Cannot verify the build runner version"
    );
    Ok(version)
}

#[cfg(not(target_os = "windows"))]
/// Start the non-admin listener and deliver its one-job credential through standard input.
pub(crate) async fn listen(name: &str, credential: String) -> Result<Child> {
    ensure!(valid(name), "Invalid guest");
    let mut child=lima().args(["shell","--workdir=/",name,"sudo","-u","job","-H","bash","-ec",
        r#"cd /home/job/actions; export RUNNER_TOOL_CACHE=/opt/hostedtoolcache; read -r cfg; exec ./run.sh --jitconfig "$cfg""#])
        .stdin(Stdio::piped()).spawn()?;
    let mut input = child.stdin.take().context("Runner input unavailable")?;
    input.write_all(credential.as_bytes()).await?;
    input.write_all(b"\n").await?;
    drop(input);
    Ok(child)
}

#[cfg(not(target_os = "windows"))]
/// Delete one owned guest (Tart or Lima) and verify its absence. Refuse all unrelated names.
pub(crate) async fn dispose(name: &str) -> Result<()> {
    ensure!(
        valid(name),
        "Refusing to delete a machine outside this installation"
    );
    #[cfg(target_os = "macos")]
    if macos_tart::exists(name).await? {
        return macos_tart::dispose(name).await;
    }
    remove_instance(name).await
}

#[cfg(not(target_os = "windows"))]
/// Delete an unpublished image after the caller checks its pending record and
/// history. Reject names outside the candidate namespace and propagate removal errors.
pub(crate) async fn discard_candidate(name: &str) -> Result<()> {
    ensure!(
        crate::images::candidate_name(name),
        "Refusing to remove an unrelated image"
    );
    remove_instance(name).await
}

#[cfg(not(target_os = "windows"))]
async fn remove_instance(name: &str) -> Result<()> {
    if lima_exists(name).await? {
        let status = timeout(
            Duration::from_secs(90),
            lima().args(["delete", "--force", name]).status(),
        )
        .await??;
        ensure!(
            status.success() && !lima_exists(name).await?,
            "Could not verify machine removal"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos_tart {
    use super::*;
    use std::path::PathBuf;

    /// Locate the `tart` executable from `GITTERUP_TART`, GitterUp's tools bundle,
    /// standard Homebrew/local paths, or `PATH`. Returns `None` if Tart is not installed.
    pub(super) fn tart_binary() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("GITTERUP_TART").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(home) = dirs::home_dir() {
            let bundled = home.join(
                "Library/Application Support/gitterup/tools/tart.app/Contents/MacOS/tart",
            );
            if bundled.is_file() {
                return Some(bundled);
            }
        }
        for candidate in ["/opt/homebrew/bin/tart", "/usr/local/bin/tart"] {
            let p = PathBuf::from(candidate);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(paths) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&paths) {
                let candidate = dir.join("tart");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn tart_home() -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os("TART_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        dirs::home_dir().map(|h| h.join(".tart"))
    }

    /// Fast filesystem check for whether Tart and `gitterup-macos-base` exist locally.
    pub(super) fn has_base_fast() -> bool {
        if tart_binary().is_none() {
            return false;
        }
        let image = std::env::var("GITTERUP_MACOS_IMAGE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| MACOS_BASE_IMAGE.to_owned());
        tart_home().is_some_and(|home| home.join("vms").join(image).join("config.json").is_file())
    }

    fn tart() -> Result<Command> {
        let bin = tart_binary().context("Install Tart to manage macOS build computers")?;
        let mut cmd = Command::new(bin);
        cmd.kill_on_drop(true)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(cmd)
    }

    async fn list_local() -> Result<Vec<String>> {
        let out = timeout(
            Duration::from_secs(20),
            tart()?
                .args(["list", "--source", "local", "-q"])
                .stdout(Stdio::piped())
                .output(),
        )
        .await??;
        ensure!(out.status.success(), "Could not list local Tart VMs");
        Ok(String::from_utf8(out.stdout)?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Return true if a local Tart VM with this exact name exists. Returns false cleanly if Tart is absent.
    pub(super) async fn exists(name: &str) -> Result<bool> {
        if tart_binary().is_none() {
            return Ok(false);
        }
        Ok(list_local().await?.iter().any(|row| row == name))
    }

    /// Verify via `tart list --source local --format json` that `gitterup-macos-base` exists and is stopped.
    pub(super) async fn base_stopped() -> bool {
        if tart_binary().is_none() {
            return false;
        }
        let image = std::env::var("GITTERUP_MACOS_IMAGE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| MACOS_BASE_IMAGE.to_owned());
        let Ok(mut cmd) = tart() else {
            return false;
        };
        let Ok(Ok(out)) = timeout(
            Duration::from_secs(15),
            cmd.args(["list", "--source", "local", "--format", "json"])
                .stdout(Stdio::piped())
                .output(),
        )
        .await
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let Ok(vms) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            return false;
        };
        vms.as_array().is_some_and(|items| {
            items.iter().any(|vm| {
                vm["Name"].as_str() == Some(image.as_str())
                    && !vm["Running"].as_bool().unwrap_or(false)
            })
        })
    }

    /// Verify Tart, the prepared macOS base VM, and free disk space before cloning a guest.
    pub(super) async fn ready(image: &str) -> Result<()> {
        ensure!(
            !image.is_empty()
                && !image.starts_with('-')
                && image
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "Invalid macOS image name"
        );
        ensure!(
            tart_binary().is_some(),
            "Install Tart to manage macOS build computers"
        );
        ensure!(
            exists(image).await?,
            "The prepared macOS image ({image}) is missing. Run macos/prepare-base.sh first."
        );
        let free = free_gib()?;
        ensure!(
            free >= RUN_GIB,
            "Free at least 15 GiB on the build drive before starting. Currently {free} GiB free."
        );
        Ok(())
    }

    fn host_memory_mb() -> u64 {
        std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|bytes| bytes / (1024 * 1024))
            .unwrap_or(16384)
    }

    /// Clone the sealed macOS base VM via APFS CoW, size CPU/RAM safely for the host,
    /// start it headlessly, and wait up to 90s for Tart Guest Agent + runner readiness.
    pub(super) async fn prepare(image: &str, name: &str) -> Result<()> {
        ensure!(
            valid(name) && !super::exists(name).await?,
            "Machine name unavailable"
        );
        let cloned = timeout(
            Duration::from_secs(60),
            tart()?.args(["clone", image, name]).status(),
        )
        .await??;
        ensure!(cloned.success(), "Could not clone the macOS base VM");

        let boot_result: Result<()> = async {
            let host_cpus = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(4);
            let vm_cpus = (host_cpus / 2).clamp(2, 4);
            let vm_mem_mb = (host_memory_mb() / 2).clamp(4096, 8192);
            let sized = timeout(
                Duration::from_secs(20),
                tart()?
                    .args([
                        "set",
                        name,
                        "--cpu",
                        &vm_cpus.to_string(),
                        "--memory",
                        &vm_mem_mb.to_string(),
                    ])
                    .status(),
            )
            .await??;
            ensure!(sized.success(), "Could not configure macOS guest resources");

            let bin = tart_binary().context("Tart binary unavailable")?;
            let mut run_cmd = Command::new(bin);
            run_cmd
                .kill_on_drop(false)
                .env_remove("GH_TOKEN")
                .env_remove("GITHUB_TOKEN")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .args(["run", "--no-graphics", "--no-audio", name]);
            let mut vm_proc = run_cmd
                .spawn()
                .context("Could not start the disposable macOS VM")?;

            let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
            let mut ready_ok = false;
            while tokio::time::Instant::now() < deadline {
                if let Some(status) = vm_proc.try_wait()? {
                    anyhow::bail!("Disposable macOS VM exited during boot ({status})");
                }
                let probe = timeout(
                    Duration::from_secs(10),
                    tart()?
                        .args([
                            "exec",
                            name,
                            "/bin/sh",
                            "-lc",
                            r#"test -x "$HOME/actions-runner/run.sh""#,
                        ])
                        .status(),
                )
                .await;
                if matches!(probe, Ok(Ok(s)) if s.success()) {
                    ready_ok = true;
                    break;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            if !ready_ok {
                let _ = vm_proc.start_kill();
                let _ = vm_proc.wait().await;
                anyhow::bail!("Timed out waiting for the disposable macOS VM to boot");
            }
            // Reap the detached `tart run` process cleanly once `dispose()` stops the VM.
            tokio::spawn(async move {
                let _ = vm_proc.wait().await;
            });
            Ok(())
        }
        .await;

        if let Err(err) = boot_result {
            let _ = dispose(name).await;
            return Err(err);
        }
        Ok(())
    }

    /// Launch the single-use GitHub Actions runner inside the disposable macOS VM over
    /// `tart exec -i`, passing the JIT config via stdin so it is never written to disk or logged.
    pub(super) async fn listen(name: &str, credential: String) -> Result<Child> {
        ensure!(valid(name), "Invalid guest");
        let mut child = tart()?
            .args([
                "exec",
                "-i",
                name,
                "/bin/sh",
                "-lc",
                r#"read -r JIT && cd "$HOME/actions-runner" && exec ./run.sh --jitconfig "$JIT""#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut input = child.stdin.take().context("Runner input unavailable")?;
        input.write_all(credential.as_bytes()).await?;
        input.write_all(b"\n").await?;
        input.flush().await?;
        drop(input);
        Ok(child)
    }

    /// Stop and delete one owned Tart macOS guest and verify its absence from `tart list`.
    pub(super) async fn dispose(name: &str) -> Result<()> {
        ensure!(
            valid(name),
            "Refusing to delete a macOS machine outside this installation"
        );
        if !exists(name).await? {
            return Ok(());
        }
        let _ = timeout(
            Duration::from_secs(40),
            tart()?.args(["stop", name, "--timeout", "30"]).status(),
        )
        .await;
        let deleted = timeout(
            Duration::from_secs(60),
            tart()?.args(["delete", name]).status(),
        )
        .await??;
        ensure!(
            deleted.success() && !exists(name).await?,
            "Could not verify macOS machine removal"
        );
        Ok(())
    }
}
#[test]
fn rejects_other_guests() {
    assert!(valid("gu-1234567890abcdefabcdef12"));
    assert!(valid(&guest_name()));
    assert_eq!(guest_name().len(), 23);
    for s in [
        "--all",
        "base",
        "gu-",
        "gu-../../../",
        "gu-1234567890abcdefabcdef123",
    ] {
        assert!(!valid(s))
    }
}

#[cfg(not(target_os = "windows"))]
/// Provision an isolated staging guest with a unique name. If installation succeeds,
/// clone it into the unused default image slot. The caller owns staging cleanup.
pub(crate) async fn stage_image(name: &str) -> Result<()> {
    available(name).await?;
    create_image(name).await?;
    ensure!(
        !has_base().await?,
        "Another setup already prepared an image."
    );
    let result = timeout(
        Duration::from_secs(120),
        lima().args(["clone", name, "gitterup-base"]).status(),
    )
    .await??;
    ensure!(result.success(), "Could not save the prepared image.");
    Ok(())
}

#[cfg(not(target_os = "windows"))]
/// Build a new template at an unused name provided by setup or image management.
/// Return an error on a collision, failed download, setup error or timeout.
pub(crate) async fn create_image(image: &str) -> Result<()> {
    ensure!(
        cfg!(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "aarch64", target_arch = "x86_64")
            )
        )),
        "The image requires Apple Silicon or Linux on ARM64 or x64"
    );
    ensure!(
        !exists(image).await?,
        "An image already exists. It was left unchanged."
    );
    let free = free_gib()?;
    ensure!(
        free >= IMAGE_GIB,
        "Free 24 GiB on the build drive before installing the image. Currently {free} GiB free."
    );
    eprintln!("Preparing Ubuntu for private checks…");
    let status = timeout(
        Duration::from_secs(600),
        lima()
            .args([
                "start",
                "-y",
                &format!("--name={image}"),
                "--cpus=3",
                "--memory=5",
                "--disk=36",
                "--plain",
                "--mount-none",
                "--containerd=none",
                if cfg!(target_os = "linux") {
                    "--vm-type=qemu"
                } else {
                    "--vm-type=vz"
                },
                "--set",
                &format!(
                    ".ssh.loadDotSSHPubKeys = false | .ssh.forwardAgent = false | .images = [{}]",
                    crate::images::source()
                ),
                "template:ubuntu-24.04",
            ])
            .stderr(Stdio::inherit())
            .status(),
    )
    .await??;
    ensure!(
        status.success(),
        "Could not download or start Ubuntu. Check your internet connection and Lima, then retry."
    );
    let result = async {
        eprintln!("Installing build tools…");
        let mut process = lima()
            .args(["shell", "--workdir=/", image, "sudo", "bash", "-s"])
            .stdin(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        process
            .stdin
            .take()
            .context("No setup input")?
            .write_all(include_bytes!("../images/ubuntu.sh"))
            .await?;
        let status = timeout(Duration::from_secs(600), process.wait()).await??;
        ensure!(status.success(), "Image preparation failed");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let stopped = timeout(
        Duration::from_secs(90),
        lima().args(["stop", image]).status(),
    )
    .await??;
    ensure!(stopped.success(), "Image did not stop");
    result?;
    eprintln!("Linux image ready.");
    Ok(())
}

/// Run an authorized single-job registration received on stdin, then tear down the guest.
/// Requires an operator-controlled pipe and a prepared image. Fails on timeout or cleanup error.
pub(crate) async fn one_job(image: &str) -> Result<()> {
    use tokio::io::AsyncReadExt;
    ready(image).await?;
    let mut credential = String::new();
    timeout(
        Duration::from_secs(30),
        tokio::io::stdin()
            .take(262145)
            .read_to_string(&mut credential),
    )
    .await??;
    let config = credential.trim();
    ensure!(
        !config.is_empty()
            && config.len() < 262144
            && config
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c)),
        "Invalid one-job registration"
    );
    let guest = guest_name();
    eprintln!("Preparing guest {guest}");
    let task = async {
        prepare(image, &guest).await?;
        let mut child = listen(&guest, config.into()).await?;
        let status = timeout(Duration::from_secs(480), child.wait()).await??;
        ensure!(status.success(), "Listener stopped unexpectedly");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    dispose(&guest).await.context("Worker cleanup failed")?;
    eprintln!("Removed guest {guest}");
    task
}

#[cfg(target_os = "windows")]
mod windows_hyperv {
    use super::*;
    use std::path::PathBuf;

    const EMBEDDED_SCRIPT: &str = include_str!("../windows/Invoke-WorkerGuest.ps1");

    fn default_root() -> PathBuf {
        PathBuf::from(r"C:\GitterUp")
    }

    pub(super) fn work_root() -> PathBuf {
        std::env::var_os("GITTERUP_WINDOWS_WORK_ROOT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_root().join("work"))
    }

    fn base_disk(image: &str) -> PathBuf {
        if image.to_ascii_lowercase().ends_with(".vhdx") {
            return PathBuf::from(image);
        }
        std::env::var_os("GITTERUP_WINDOWS_BASE_VHDX")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_root().join("base.vhdx"))
    }

    fn credential_path() -> PathBuf {
        std::env::var_os("GITTERUP_WINDOWS_CREDENTIAL")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_root().join("guest-credential.xml"))
    }

    fn switch_name() -> String {
        std::env::var("GITTERUP_WINDOWS_SWITCH")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "Default Switch".into())
    }

    /// Locate `Invoke-WorkerGuest.ps1` via env override, next to the executable,
    /// under `C:\GitterUp\`, or extract the embedded copy into the work directory.
    fn script_path() -> Result<PathBuf> {
        if let Some(path) = std::env::var_os("GITTERUP_WINDOWS_SCRIPT").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(path);
            ensure!(p.is_file(), "Windows worker script not found at {}", p.display());
            return Ok(p);
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            for candidate in [
                dir.join("Invoke-WorkerGuest.ps1"),
                dir.join("windows").join("Invoke-WorkerGuest.ps1"),
            ] {
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
            if let Some(parent) = dir.parent() {
                let sibling = parent.join("Invoke-WorkerGuest.ps1");
                if sibling.is_file() {
                    return Ok(sibling);
                }
            }
        }
        let standard = default_root().join("Invoke-WorkerGuest.ps1");
        if standard.is_file() {
            return Ok(standard);
        }
        let work = work_root();
        std::fs::create_dir_all(&work)?;
        let extracted = work.join("Invoke-WorkerGuest.ps1");
        let needs_write = std::fs::read_to_string(&extracted)
            .map(|existing| existing != EMBEDDED_SCRIPT)
            .unwrap_or(true);
        if needs_write {
            std::fs::write(&extracted, EMBEDDED_SCRIPT)?;
        }
        Ok(extracted)
    }

    /// Build a PowerShell 7 (`pwsh`) command invoking `Invoke-WorkerGuest.ps1`
    /// with GitHub tokens stripped and `CREATE_NO_WINDOW` so background worker calls never flash a console.
    pub(super) fn pwsh(action: &str, image: &str, guest: Option<&str>) -> Result<Command> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = script_path()?;
        let mut cmd = Command::new("pwsh");
        cmd.creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .args(["-Action", action, "-BaseDisk"])
            .arg(base_disk(image))
            .arg("-WorkRoot")
            .arg(work_root())
            .arg("-CredentialPath")
            .arg(credential_path())
            .args(["-SwitchName", &switch_name()]);
        if let Some(name) = guest {
            cmd.args(["-GuestName", name]);
        }
        Ok(cmd)
    }
}

#[cfg(target_os = "windows")]
/// Locate the Windows Hyper-V differencing-disk work directory so disk space checks measure the build drive.
pub(crate) fn storage_dir() -> Result<std::path::PathBuf> {
    let dir = windows_hyperv::work_root();
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
    }
    Ok(dir)
}

#[cfg(target_os = "windows")]
/// Look up an exact Hyper-V VM name without starting it. Return false if absent or an error if Hyper-V fails.
pub(crate) async fn exists(name: &str) -> Result<bool> {
    if !valid(name) {
        return Ok(false);
    }
    let out = timeout(
        Duration::from_secs(20),
        windows_hyperv::pwsh("Exists", "gitterup-base", Some(name))?
            .stdout(Stdio::piped())
            .output(),
    )
    .await??;
    ensure!(out.status.success(), "Could not check local Hyper-V VMs");
    Ok(String::from_utf8(out.stdout)?.trim().eq_ignore_ascii_case("true"))
}

#[cfg(target_os = "windows")]
/// Report whether the configured Windows base VHDX and DPAPI credential are ready.
pub(crate) async fn has_base() -> Result<bool> {
    Ok(ready("gitterup-base").await.is_ok())
}

#[cfg(target_os = "windows")]
/// Check Hyper-V, base VHDX, Default Switch, DPAPI guest credential, and free disk space before preparing a guest.
pub(crate) async fn ready(image: &str) -> Result<()> {
    let out = timeout(
        Duration::from_secs(30),
        windows_hyperv::pwsh("Ready", image, None)?
            .stderr(Stdio::piped())
            .output(),
    )
    .await??;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        anyhow::bail!(
            "{}",
            if detail.is_empty() {
                "Windows Hyper-V worker prerequisites are not ready. See windows/README.md."
            } else {
                &detail
            }
        );
    }
    let free = free_gib()?;
    ensure!(
        free >= RUN_GIB,
        "Free at least 15 GiB on the build drive before starting. Currently {free} GiB free."
    );
    Ok(())
}

#[cfg(target_os = "windows")]
/// Verify a new guest name is safe and unused on Hyper-V. Return an error on any collision.
pub(crate) async fn available(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !exists(name).await?,
        "Machine name unavailable"
    );
    Ok(())
}

#[cfg(target_os = "windows")]
/// Provision a disposable Generation 2 Hyper-V VM from the base VHDX and wait for Heartbeat and guest readiness.
pub(crate) async fn prepare(image: &str, name: &str) -> Result<()> {
    ensure!(
        valid(name) && !exists(name).await?,
        "Machine name unavailable"
    );
    let out = timeout(
        Duration::from_secs(210),
        windows_hyperv::pwsh("Prepare", image, Some(name))?
            .stderr(Stdio::piped())
            .output(),
    )
    .await??;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        anyhow::bail!(
            "{}",
            if detail.is_empty() {
                "Could not start a fresh Windows Hyper-V guest"
            } else {
                &detail
            }
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
/// Start the GitHub Actions single-use runner inside the Windows guest over PowerShell Direct,
/// piping the JIT configuration via standard input so it is never written to disk.
/// Inherits stderr so any PowerShell failure is recorded in `worker.log` without logging the JIT config.
pub(crate) async fn listen(name: &str, credential: String) -> Result<Child> {
    ensure!(valid(name), "Invalid guest");
    let mut child = windows_hyperv::pwsh("Listen", "gitterup-base", Some(name))?
        .stdin(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut input = child.stdin.take().context("Runner input unavailable")?;
    input.write_all(credential.as_bytes()).await?;
    input.write_all(b"\n").await?;
    drop(input);
    Ok(child)
}

#[cfg(target_os = "windows")]
/// Force-stop and remove one GitterUp Hyper-V guest and delete its child differencing VHDX.
pub(crate) async fn dispose(name: &str) -> Result<()> {
    ensure!(
        valid(name),
        "Refusing to delete a machine outside this installation"
    );
    let out = timeout(
        Duration::from_secs(110),
        windows_hyperv::pwsh("Dispose", "gitterup-base", Some(name))?
            .stderr(Stdio::piped())
            .output(),
    )
    .await??;
    ensure!(
        out.status.success() && !exists(name).await?,
        "Could not verify Windows guest removal"
    );
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) async fn verify_image(_image: &str, _guest: &str) -> Result<String> {
    anyhow::bail!("Windows images are prepared manually as a Generation 2 Hyper-V VHDX. See windows/README.md.")
}

#[cfg(target_os = "windows")]
pub(crate) async fn runner_version(_name: &str) -> Result<String> {
    anyhow::bail!("Windows images are prepared manually as a Generation 2 Hyper-V VHDX. See windows/README.md.")
}

#[cfg(target_os = "windows")]
pub(crate) async fn discard_candidate(_name: &str) -> Result<()> {
    anyhow::bail!("Windows images are managed manually. See windows/README.md.")
}

#[cfg(target_os = "windows")]
pub(crate) async fn stage_image(_name: &str) -> Result<()> {
    anyhow::bail!("Windows images are prepared manually as a Generation 2 Hyper-V VHDX. See windows/README.md.")
}

#[cfg(target_os = "windows")]
pub(crate) async fn create_image(_image: &str) -> Result<()> {
    anyhow::bail!("Windows images are prepared manually as a Generation 2 Hyper-V VHDX. See windows/README.md.")
}
