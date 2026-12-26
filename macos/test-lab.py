"""Run isolated guest-lab failure tests on Apple Silicon without a macOS download."""

import fcntl
import os
import pathlib
import subprocess
import tempfile
import uuid


def _exercise(lab):
    executable = pathlib.Path(__file__).resolve().parents[1] / "target/guest-lab"

    def reject(operation, expected, *args):
        """Run one invalid operation. Fail the test on success or unexpected errors."""
        result = subprocess.run(
            [executable, operation, lab, *args], capture_output=True, text=True, timeout=20
        )
        assert result.returncode == 1, (operation, result.returncode)
        assert expected in result.stderr, result.stderr

    lab.chmod(0o755)
    reject("trial", "private folder")
    lab.chmod(0o700)
    # Lock the directory itself as the manager does.
    descriptor = os.open(lab, os.O_RDONLY)
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        reject("trial", "one operation at a time")
    finally:
        os.close(descriptor)
    installer = lab / "sample.dmg"
    installer.write_bytes(bytes(1024))
    installer.chmod(0o600)
    reject("setup-compiler", "complete Apple disk image", installer)
    installer.write_bytes(b"koly" + bytes(508))
    alias = lab / "alias.dmg"
    alias.symlink_to(installer)
    reject("setup-compiler", "without links", alias)
    alias.unlink()
    os.link(installer, alias)
    reject("setup-compiler", "private Command Line Tools", alias)
    alias.unlink()
    installer.chmod(0o666)
    reject("setup-compiler", "private Command Line Tools", installer)
    installer.chmod(0o600)
    stale_disk = lab / ("compiler-" + str(uuid.uuid4()))
    stale_disk.mkdir()
    reject("setup-compiler", "earlier compiler disk", installer)
    stale_disk.rmdir()
    base = lab / "base"
    base.mkdir()
    staging = lab / "installing"
    staging.mkdir()
    reject("trial", "unfinished")
    staging.rmdir()
    stale = lab / ("trial-" + str(uuid.uuid4()))
    stale.mkdir()
    reject("trial", "earlier trial")
    assert stale.is_dir()
    stale.rmdir()
    for name in ("hardware.json", "disk.img", "auxiliary"):
        (base / name).write_bytes(b"invalid")
        (base / name).chmod(0o400)
    reject("trial", "Guest lab failed")
    assert not list(lab.glob("trial-*"))
    assert not (lab / ".guest-lab-trial.json").exists()
    assert all(p.read_bytes() == b"invalid" and p.stat().st_mode & 0o777 == 0o400 for p in base.iterdir())
    (base / "disk.img").unlink()
    (base / "disk.img").symlink_to(base / "auxiliary")
    reject("trial", "Cannot clone")
    assert not list(lab.glob("trial-*"))
    assert not (lab / ".guest-lab-trial.json").exists()
    assert (base / "auxiliary").read_bytes() == b"invalid"
    print("Passed permissions, lock, interrupted trial, invalid hardware and symbolic link checks.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        _exercise(pathlib.Path(scratch))
