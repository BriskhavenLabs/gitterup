"""Check the offline setup path with a hidden window and a throwaway copy."""

import fcntl
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

source = Path(__file__).resolve().parent
parts = ("hardware.json", "disk.img", "auxiliary")


def _identity(folder):
    """Collect file numbers and modification times. Fail on missing files."""
    return [(p.stat().st_ino, p.stat().st_mtime_ns) for p in (folder / f for f in parts)]


def _inspect_volume(scratch, fixture):
    """Check only the outer test volume. Raise on changed bytes or extra files."""
    volume = scratch / "test-volume.iso"
    mount = scratch / "mount"
    mount.mkdir()
    subprocess.run(["hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-noautoopen",
                    "-mountpoint", mount, volume], check=True)
    try:
        if [item.name for item in mount.iterdir()] != ["Command Line Tools.dmg"]:
            raise RuntimeError("Unexpected files on installer volume")
        if (mount / "Command Line Tools.dmg").read_bytes() != fixture.read_bytes():
            raise RuntimeError("Installer bytes changed")
        print("Only the selected installer was present. Bytes matched.")
    finally:
        subprocess.run(["hdiutil", "detach", "-quiet", mount], check=True)


def _exercise(base, scratch):
    """Compile a hidden helper and verify startup, shutdown and safe reuse."""
    tool = scratch / "test-helper"
    subprocess.run([
        "swiftc", "-D", "GUEST_LAB_TEST", "-parse-as-library", "-warnings-as-errors",
        "-target", "arm64-apple-macos14.0", source / "GuestLab.swift", source / "CompilerDisk.swift", source / "Recovery.swift",
        source / "Setup.swift", source / "Workspace.swift", source / "WorkspaceTest.swift", "-o", tool,
    ], check=True)
    subprocess.run(["codesign", "-f", "-s", "-", "--entitlements",
                    source / "virtualization.entitlements", tool], check=True)
    subprocess.run([tool, "test-replies"], timeout=10, check=True)
    subprocess.run(["cp", "-cR", base, scratch / "base"], check=True)

    shutil.copyfile(source.parent / "target/guest-tools.iso", scratch / "guest-tools.iso")

    def run(operation, reject=False, expected="shut down macOS", extra=()):
        """Run a bounded operation, validating its exit and the expected refusal."""
        result = subprocess.run(
            [tool, operation, scratch, *extra], timeout=120, text=True, capture_output=True
        )
        if result.returncode != int(reject):
            raise RuntimeError(operation, result.stdout, result.stderr)
        if reject and expected not in result.stderr:
            raise RuntimeError(result.stderr)
        if reject:
            print("Refused as expected.", expected)
        else:
            print(result.stdout.strip())

    setup = scratch / "setup"
    run("prepare")
    initial = _identity(setup)
    machine_id = (setup / "machine-id").read_bytes()
    run("prepare")
    if initial != _identity(setup):
        raise RuntimeError("Setup replaced the existing copy")
    run("trial-prepared", reject=True)
    run("verify", reject=True)
    run("verify-build", reject=True)
    # Simulate a shutdown receipt only on the never-started test fixture.
    # The interactive shutdown delegate requires a separate hands-on test.
    print("Testing clone selection with a simulated shutdown record.")
    marker = setup / "clean-shutdown"
    marker.write_bytes(machine_id)
    marker.chmod(0o600)
    ready = _identity(setup)
    run("verify-build", reject=True, expected="No workspace reply")
    if list(scratch.glob("trial-*")) or (scratch / ".guest-lab-trial.json").exists():
        raise RuntimeError("Unverified guest was not removed")
    run("trial-prepared")
    if ready != _identity(setup) or list(scratch.glob("trial-*")):
        raise RuntimeError("Trial changed the setup copy or left guest files")
    fixture = scratch / "fixture.dmg"
    source_dir = scratch / "sample"
    source_dir.mkdir()
    (source_dir / "example").write_text("Offline installer fixture")
    subprocess.run(["hdiutil", "create", "-quiet", "-fs", "HFS+", "-srcfolder",
                    source_dir, fixture], check=True)
    fixture.chmod(0o600)
    for operation in ("setup-compiler", "setup-tools", "setup"):
        run(operation, extra=(fixture,) if operation == "setup-compiler" else ())
        if operation == "setup-compiler":
            _inspect_volume(scratch, fixture)
        if list(scratch.glob("compiler-*")):
            raise RuntimeError("Setup left an installer volume behind")
        if marker.exists() or machine_id != (setup / "machine-id").read_bytes():
            raise RuntimeError("Forced stop left the guest eligible or changed its identity")
        run("trial-prepared", reject=True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Pass the lab directory containing the installed base.")
    root = Path(sys.argv[1]).resolve()
    handle = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        base = root / "base"
        if base.is_symlink() or set(p.name for p in base.iterdir()) != set(parts):
            sys.exit("Expected an installed lab base")
        original = _identity(base)
        with tempfile.TemporaryDirectory(dir=root) as folder:
            _exercise(base, Path(folder))
        if original != _identity(base):
            sys.exit("Base files changed")
        print("Hidden startup, forced stops and simulated selection passed. Base metadata unchanged.")
    finally:
        os.close(handle)
