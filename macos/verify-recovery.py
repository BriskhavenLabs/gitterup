"""Interrupt a real guest, exercise refusal cases and recover in the same lab."""

import os
import pathlib
import selectors
import subprocess
import sys
import time

tool = pathlib.Path(__file__).resolve().parents[1] / "target/guest-lab"


def _interrupt(root):
    """Kill only the test process after successful startup. Raise on a failed launch."""
    child = subprocess.Popen([tool, "trial", root], stdout=subprocess.PIPE, text=True)
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(child.stdout, selectors.EVENT_READ)
            if not selector.select(timeout=60):
                raise TimeoutError("Guest did not start in time")
            if "isolated guest started" not in child.stdout.readline():
                raise RuntimeError("Expected a clean lab and a running guest")
    finally:
        if child.poll() is None:
            child.kill()
        child.wait(timeout=10)
    folder, = root.glob("trial-*")
    return folder


def _check(root, expected):
    """Require recovery to reject the test condition without deleting any entries."""
    result = subprocess.run([tool, "recover", root], capture_output=True, text=True, timeout=20)
    if result.returncode != 1 or expected not in result.stderr:
        raise RuntimeError("Unexpected recovery result", result.returncode, result.stderr)


def _exercise(root):
    """Exercise real crash recovery. Raise if any file is removed before validation."""
    record = root / ".guest-lab-trial.json"
    if record.exists() or list(root.glob("trial-*")):
        raise RuntimeError("Start with a clean lab")
    folder = _interrupt(root)
    expected = {"disk.img", "auxiliary", "hardware.json"}
    if not record.is_file() or {p.name for p in folder.iterdir()} != expected:
        raise RuntimeError("Missing guest files or recovery record")
    unexpected = folder / "unrecognized"
    with unexpected.open("x") as extra:
        extra.write("preserve")
    _check(root, "unexpected files")
    assert unexpected.read_text() == "preserve"
    unexpected.unlink()
    time.sleep(3)
    disk = folder / "disk.img"
    with disk.open("rb"):
        _check(root, "idle")
    original = folder / "hardware.json"
    saved = root / "saved-test-hardware"
    if saved.exists() or saved.is_symlink():
        raise RuntimeError("Test backup already exists")
    original.rename(saved)
    try:
        original.symlink_to(saved)
        _check(root, "linked")
        original.unlink()
        with original.open("xb") as copy:
            copy.write(saved.read_bytes())
        original.chmod(0o600)
        _check(root, "replaced")
        original.unlink()
    finally:
        if not os.path.lexists(original):
            saved.rename(original)
    if {p.name for p in folder.iterdir()} != expected:
        raise RuntimeError("Refusal removed files")
    print("Interrupted trial retained. Extra, open, linked and replaced files blocked recovery.")
    return folder


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Pass the directory of a clean lab with an installed base.")
    lab = pathlib.Path(sys.argv[1])
    old = _exercise(lab)
    subprocess.run([tool, "trial", lab], check=True, timeout=120)
    if old.exists() or list(lab.glob("trial-*")) or (lab / ".guest-lab-trial.json").exists():
        sys.exit("Recovery left trial data")
    subprocess.run([tool, "recover", lab], check=True, timeout=20)
    print("Automatic recovery, replacement guest and repeated cleanup passed.")
