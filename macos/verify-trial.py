"""Run two real guest trials and compare the base metadata and disposable disks."""

import pathlib
import subprocess
import sys
import time
import uuid


def _snapshot(folder):
    """Return disk identities, modes and write times. Raise on a missing or linked file."""
    records = {}
    for name in ("disk.img", "hardware.json", "auxiliary"):
        path = folder / name
        if path.is_symlink() or not path.is_file():
            raise RuntimeError("Expected regular guest files")
        info = path.stat()
        records[name] = (info.st_ino, info.st_size, info.st_mtime_ns, info.st_mode)
    return records


def _run(root, base):
    """Observe a single test. Fail if a trial touches the base or leaves a guest behind."""
    executable = pathlib.Path(__file__).resolve().parents[1] / "target/guest-lab"
    process = subprocess.Popen([executable, "trial", root])
    folder = None
    try:
        until = time.monotonic() + 120
        while process.poll() is None:
            if time.monotonic() > until:
                raise TimeoutError("Guest trial timed out. Inspect the lab before retrying.")
            candidates = list(root.glob("trial-*"))
            if folder is None and len(candidates) == 1 and (candidates[0] / "disk.img").exists():
                folder = candidates[0]
                uuid.UUID(folder.name[6:])
                copies = _snapshot(folder)
                for name, record in copies.items():
                    if record[0] == base[name][0]:
                        raise RuntimeError("The guest reopened an original file")
                conflict = subprocess.run(
                    [executable, "trial", root], capture_output=True, text=True, timeout=10
                )
                if conflict.returncode != 1 or "one operation at a time" not in conflict.stderr:
                    raise RuntimeError("A concurrent trial was not refused by the lock")
            time.sleep(0.25)
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=20)
    if process.returncode or folder is None or list(root.glob("trial-*")):
        raise RuntimeError("Failed launch or incomplete removal")
    if _snapshot(root / "base") != base:
        raise RuntimeError("Base file metadata changed")
    return folder.name


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Pass one lab directory containing an installed base.")
    lab = pathlib.Path(sys.argv[1])
    baseline = _snapshot(lab / "base")
    if any(record[3] & 0o222 for record in baseline.values()):
        sys.exit("Expected read-only base files.")
    first = _run(lab, baseline)
    second = _run(lab, baseline)
    if first == second:
        sys.exit("Guest folder name was reused")
    print("Two separate guests removed. Base file identities, sizes, write times and modes unchanged.")
