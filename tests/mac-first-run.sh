#!/bin/bash
# Run from the repository root with --live and a built release binary.
# Download Lima and Ubuntu in a temporary Apple Silicon profile, then test
# reuse after restart. Add --repair to simulate a missing compiler and test
# a replacement. Exit on errors and retain failed profiles for inspection.
set -euo pipefail
[[ ($# == 1 || ($# == 2 && $2 == --repair)) && $1 == --live && $(uname -sm) == 'Darwin arm64' ]] || {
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

# Compare the observed steps in a log with the expected comma-separated
# sequence. Fail if a step is missing, repeated or out of order.
check_progress() {
  local observed
  observed=$(sed -n -e 's/^Downloading and verifying Lima…$/lima/p' \
    -e 's/^Preparing Ubuntu for private checks…$/ubuntu/p' \
    -e 's/^Installing build tools…$/tools/p' \
    -e 's/^Starting a temporary computer…$/verify/p' \
    -e 's/^Running the sample build…$/sample/p' \
    -e 's/^Removing the temporary computer…$/cleanup/p' "$1" | paste -sd, -)
  [[ "$observed" == "$2" ]] || { echo "Unexpected setup steps in $1 ($observed)" >&2; return 1; }
}

trial_setup > "$root/before.json"
grep -q '"lima":false' "$root/before.json"
grep -q '"issue":null' "$root/before.json"
[[ ! -e "$tool" ]]
echo "Preparing a Mac profile without Lima or Homebrew on PATH."
trial_setup --prepare > "$root/prepare.log" 2>&1
check_progress "$root/prepare.log" lima,ubuntu,tools,verify,sample,cleanup
grep -q "Sample build passed. Temporary computer removed." "$root/prepare.log"
identity=$(stat -f '%i:%m' "$tool")
trial_setup > "$root/after.json"
grep -q '"lima":true' "$root/after.json"
grep -q '"template":true' "$root/after.json"
grep -q '"cleanupPending":false' "$root/after.json"
echo "Verifying the existing image from a new process."
trial_setup --prepare > "$root/reuse.log" 2>&1
check_progress "$root/reuse.log" verify,sample,cleanup
[[ $(stat -f '%i:%m' "$tool") == "$identity" && ! -e "$data/setup-guest" ]]
[[ $(isolated_mac_command "$tool" list --format '{{.Name}} {{.Status}}') == "gitterup-base Stopped" ]]
if [[ ${2:-} == --repair ]]; then
  echo "Simulating a missing compiler in the temporary profile."
  isolated_mac_command "$tool" start -y gitterup-base > "$root/start.log" 2>&1
  isolated_mac_command "$tool" shell --workdir=/ gitterup-base sudo mv /usr/bin/cc /usr/bin/cc.disabled
  isolated_mac_command "$tool" stop gitterup-base > "$root/stop.log" 2>&1
  if trial_setup --prepare > "$root/broken.log" 2>&1; then
    echo "The missing compiler was not detected." >&2
    exit 1
  fi
  grep -q 'sample program could not be built' "$root/broken.log"
  [[ ! -e "$data/setup-guest" && ! -e "$data/worker-images.json" ]]
  [[ $(isolated_mac_command "$tool" list --format '{{.Name}} {{.Status}}') == "gitterup-base Stopped" ]]
  echo "Failed copy removed. Building a replacement."
  isolated_mac_command "$binary" --data "$data" image update > "$root/update.log" 2>&1
  check_progress "$root/update.log" ubuntu,tools,verify,sample,cleanup
  history="$data/worker-images.json"
  candidate=$(/usr/bin/plutil -extract current raw -o - "$history")
  [[ $candidate =~ ^guimg-[0-9a-f]{16}$ ]]
  [[ $(/usr/bin/plutil -extract previous raw -o - "$history") == gitterup-base ]]
  before=$(shasum -a 256 "$history")
  if isolated_mac_command "$binary" --data "$data" image rollback > "$root/rollback.log" 2>&1; then
    echo "Rollback to the broken image was accepted." >&2
    exit 1
  fi
  grep -q 'sample program could not be built' "$root/rollback.log"
  [[ $(shasum -a 256 "$history") == "$before" ]]
  trial_setup --prepare > "$root/recovered.log" 2>&1
  grep -q 'Sample build passed' "$root/recovered.log"
  [[ ! -e "$data/image-probe" && ! -e "$data/image-candidate" && ! -e "$data/setup-guest" ]]
  isolated_mac_command "$tool" delete --force "$candidate"
  echo "Replacement passed. Rollback to a broken image was refused."
fi
isolated_mac_command "$tool" delete --force gitterup-base
[[ -z $(isolated_mac_command "$tool" list --format '{{.Name}}') ]]
rm -rf -- "$root"
trap - EXIT
echo "Private Lima installation, restart, image reuse and cleanup passed."
