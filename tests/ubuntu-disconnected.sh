#!/usr/bin/env bash
# Run inside a new worker bundle on a disposable, prepared Ubuntu account
# after disconnecting an older version. Takes no arguments. Fail on an
# unexpected replacement, wrong refusal or changed worker executable.
set -euo pipefail
umask 077
data="$HOME/.local/share/gitterup"
app="$HOME/.local/bin/gitterup"
[[ -f "$data/manager.lock" && -f "$data/upgrade.lock" && -f "$app" &&
   ! -e "$data/worker-link.json" && ! -L "$data/worker-link.json" &&
   ! -e "$data/assigned-guest" && ! -L "$data/assigned-guest" ]] || exit 1
[[ $(systemctl --user show -p ActiveState --value gitterup-worker.service) == inactive ]] || exit 1
before=$(sha256sum "$app")
log=$(mktemp)
trap 'rm -f "$log"' EXIT

# Expect the message in the first argument. The second optionally names a
# lock to hold in the parent. Fail if the installer changes the executable.
refuse() (
    if [[ -n ${2:-} ]]; then
        exec 7>>"$data/$2"
        flock -n 7
    fi
    if printf 'y\nn\n' | ./install-worker.sh >"$log" 2>&1; then exit 1; fi
    grep -Fq "$1" "$log"
    [[ $(sha256sum "$app") == "$before" ]]
)
refuse "Close the running worker" manager.lock
refuse "A check or update is starting" upgrade.lock
refuse "Stopped."
grep -Fq "This computer is disconnected" "$log"
echo "Both locks and declined replacement preserved the installed executable."
