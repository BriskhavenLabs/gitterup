#!/bin/bash
# Run from the repository root with --live and a built release binary.
# Download Lima and Ubuntu in a temporary Apple Silicon profile, then test
# reuse after restart. Exit on errors and retain failed profiles for inspection.
set -euo pipefail
[[ $# == 1 && $1 == --live && $(uname -sm) == 'Darwin arm64' ]] || {
  echo "Run on Apple Silicon with --live to download and verify a fresh build image." >&2
  exit 1
}
binary="$PWD/target/release/gitterup"
[[ -x "$binary" ]]
root=$(mktemp -d /tmp/gu.XXXXXX)
trap 'echo "Trial retained at $root" >&2' EXIT
data="$root/App Data"
mkdir "$root/home" "$data"
tool="$data/lima-2.3.0/bin/limactl"

# Launch the supplied program with only system tools and isolated storage.
# Pass remaining arguments unchanged and return the exit status of the program.
isolated_mac_command() {
  /usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$root/home" USER="$USER" \
    LIMA_HOME="$root/l" TMPDIR="$root/" "$@"
}

# Inspect the profile or pass --prepare to install and verify the image.
# Print inspection JSON on success and propagate setup errors to the caller.
trial_setup() {
  isolated_mac_command "$binary" --data "$data" preflight "$@"
}

trial_setup > "$root/before.json"
grep -q '"lima":false' "$root/before.json"
grep -q '"issue":null' "$root/before.json"
[[ ! -e "$tool" ]]
echo "Preparing a Mac profile without Lima or Homebrew on PATH."
trial_setup --prepare > "$root/prepare.log" 2>&1
identity=$(stat -f '%i:%m' "$tool")
trial_setup > "$root/after.json"
grep -q '"lima":true' "$root/after.json"
grep -q '"template":true' "$root/after.json"
grep -q '"cleanupPending":false' "$root/after.json"
echo "Verifying the existing image from a new process."
trial_setup --prepare > "$root/reuse.log" 2>&1
[[ $(stat -f '%i:%m' "$tool") == "$identity" && ! -e "$data/setup-guest" ]]
[[ $(isolated_mac_command "$tool" list --format '{{.Name}} {{.Status}}') == "gitterup-base Stopped" ]]
isolated_mac_command "$tool" delete --force gitterup-base
[[ -z $(isolated_mac_command "$tool" list --format '{{.Name}}') ]]
rm -rf -- "$root"
trap - EXIT
echo "Private Lima installation, restart, image reuse and cleanup passed."
