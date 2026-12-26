//! Disposable Lima guests. Commands never run through a shell on the host.
use anyhow::{Context, Result, ensure};
use std::process::Stdio;
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    time::{Duration, timeout},
};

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

/// Generate a compact guest name for Lima’s limited socket paths. No arguments or errors.
pub(crate) fn guest_name() -> String {
    let id = uuid::Uuid::new_v4();
    let suffix = data_encoding::BASE32_NOPAD.encode(&id.as_bytes()[..12]);
    format!("gu-{}", suffix.to_ascii_lowercase())
}

/// Check a generated guest name before using it in a path. No I/O or errors.
pub(crate) fn valid(name: &str) -> bool {
    name.strip_prefix("gu-").is_some_and(|id| match id.len() {
        24 => id.bytes().all(|b| b.is_ascii_hexdigit()),
        20 => id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)),
        _ => false,
    })
}

/// Look up the exact Lima instance name without starting it. Return false
/// if absent, or an error if inventory fails or times out.
pub(crate) async fn exists(name: &str) -> Result<bool> {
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

/// Report whether the default template exists. Return Lima inspection failures.
pub(crate) async fn has_base() -> Result<bool> {
    exists("gitterup-base").await
}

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

/// Return whole GiB free on the build drive. Propagate storage and measurement errors.
pub(crate) fn free_gib() -> Result<u64> {
    let mut path = storage_dir()?;
    while !path.try_exists()? {
        ensure!(path.pop(), "Cannot locate the build drive");
    }
    Ok(fs2::available_space(path)? / (1024 * 1024 * 1024))
}

/// Minimum whole GiB available to clone and run a guest.
pub(crate) const RUN_GIB: u64 = 15;
/// Minimum whole GiB available to install a new template.
pub(crate) const IMAGE_GIB: u64 = 24;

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
        exists(image)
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

/// Verify a new guest name is safe and unused. Return an error on any collision.
pub(crate) async fn available(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !exists(name).await?,
        "Machine name unavailable"
    );
    Ok(())
}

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

/// Delete one owned guest and verify its absence. Refuse all unrelated names.
pub(crate) async fn dispose(name: &str) -> Result<()> {
    ensure!(
        valid(name),
        "Refusing to delete a machine outside this installation"
    );
    remove_instance(name).await
}

/// Delete an unpublished image after the caller checks its pending record and
/// history. Reject names outside the candidate namespace and propagate removal errors.
pub(crate) async fn discard_candidate(name: &str) -> Result<()> {
    ensure!(
        crate::images::candidate_name(name),
        "Refusing to remove an unrelated image"
    );
    remove_instance(name).await
}

async fn remove_instance(name: &str) -> Result<()> {
    if exists(name).await? {
        let status = timeout(
            Duration::from_secs(90),
            lima().args(["delete", "--force", name]).status(),
        )
        .await??;
        ensure!(
            status.success() && !exists(name).await?,
            "Could not verify machine removal"
        );
    }
    Ok(())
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
