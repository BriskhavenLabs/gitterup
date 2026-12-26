#!/usr/bin/env bash
# Test a universal Ubuntu archive supplied as the only argument. Run both
# executables without network or host mounts. Fail if the installer selects
# the wrong processor or makes account changes before checking prerequisites.
set -euo pipefail
[[ $# == 1 && -f "$1" ]] || { echo "Supply the universal .tar.gz archive." >&2; exit 1; }
# Reject extra files and machine-specific metadata before running the installer.
python3 - "$1" <<'PYTHON'
import sys
import tarfile

expected = {"gitterup-worker/" + path for path in (
    "install-worker.sh", "gitterup-worker.service",
    "bin/aarch64/gitterup", "bin/x86_64/gitterup",
)}
with tarfile.open(sys.argv[1]) as archive:
    for member in archive:
        assert not member.uid and not member.gid and not member.pax_headers
        assert member.uname in ("root", "") and member.gname in ("root", "")
        if member.isdir():
            assert member.name in ("gitterup-worker", "gitterup-worker/bin",
                                   "gitterup-worker/bin/aarch64", "gitterup-worker/bin/x86_64")
        else:
            assert member.isfile()
            expected.remove(member.name)
    assert not expected
PYTHON
for platform in arm64 amd64; do
    docker run --rm -i --platform "linux/$platform" --network none --cap-drop ALL \
        --user 1000:1000 --workdir /tmp --env HOME=/tmp/user ubuntu:24.04 bash -euc '
        mkdir -m 700 "$HOME"
        tar -xzf -
        cd gitterup-worker
        cpu=$(uname -m)
        case "$cpu" in
            aarch64) other=x86_64 ;;
            x86_64) other=aarch64 ;;
            *) exit 1 ;;
        esac
        test "$(find . -type f | wc -l)" -eq 4
        test -f gitterup-worker.service
        "./bin/$cpu/gitterup" --version
        for action in "" --update --status; do
            if ./install-worker.sh $action >log 2>&1; then exit 1; fi
            grep -q "Sign in to a session with a user service manager" log
        done
        mv "bin/$cpu/gitterup" gitterup
        if ./install-worker.sh >log 2>&1; then exit 1; fi
        grep -q "Keep the installer" log
        cp "bin/$other/gitterup" "bin/$cpu/gitterup"
        if ./install-worker.sh >log 2>&1; then exit 1; fi
        grep -q "Download the worker for $cpu" log
        mv bin unused
        if ./install-worker.sh >log 2>&1; then exit 1; fi
        grep -q "Sign in to a session with a user service manager" log
        test ! -e "$HOME/.local" && test ! -e "$HOME/.config"
        echo "$cpu verified universal and single-processor selection, missing and mismatched executables."
    ' < "$1"
done
