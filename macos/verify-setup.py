"""Check the offline setup path with a hidden window and a throwaway copy."""

import fcntl
import os
from pathlib import Path
import subprocess
import sys
import tempfile

source = Path(__file__).resolve().parent
parts = ("hardware.json", "disk.img", "auxiliary")


def _identity(folder):
    """Collect file numbers and modification times. Fail on missing files."""
    return [(p.stat().st_ino, p.stat().st_mtime_ns) for p in (folder / f for f in parts)]


def _exercise(base, scratch):
    """Compile a hidden helper and verify startup, shutdown and safe reuse."""
    tool = scratch / "test-helper"
    subprocess.run([
        "swiftc", "-D", "GUEST_LAB_TEST", "-parse-as-library", "-warnings-as-errors",
        "-target", "arm64-apple-macos14.0", source / "GuestLab.swift", source / "Recovery.swift",
        source / "Setup.swift", "-o", tool,
    ], check=True)
    subprocess.run(["codesign", "-f", "-s", "-", "--entitlements",
                    source / "virtualization.entitlements", tool], check=True)
    subprocess.run(["cp", "-cR", base, scratch / "base"], check=True)

    def run(operation, reject=False):
        """Run a bounded operation, validating its exit and the expected refusal."""
        result = subprocess.run(
            [tool, operation, scratch], timeout=120, text=True, capture_output=True
        )
        if result.returncode != int(reject):
            raise RuntimeError(operation, result.stdout, result.stderr)
        if reject and "shut down macOS" not in result.stderr:
            raise RuntimeError(result.stderr)
        print(result.stdout.strip() or "Refused an unsealed setup disk.")

    setup = scratch / "setup"
    run("prepare")
    initial = _identity(setup)
    machine_id = (setup / "machine-id").read_bytes()
    run("prepare")
    if initial != _identity(setup):
        raise RuntimeError("Setup replaced the existing copy")
    run("trial-prepared", reject=True)
    # Simulate a shutdown receipt only on the never-started test fixture.
    # The interactive shutdown delegate requires a separate hands-on test.
    print("Testing clone selection with a simulated shutdown record.")
    marker = setup / "clean-shutdown"
    marker.write_bytes(machine_id)
    marker.chmod(0o600)
    ready = _identity(setup)
    run("trial-prepared")
    if ready != _identity(setup) or list(scratch.glob("trial-*")):
        raise RuntimeError("Trial changed the setup copy or left guest files")
    for _ in range(2):
        run("setup")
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
