#!/usr/bin/env bash
# Run from an extracted installer on a fresh disposable Ubuntu account with
# enough resources and CPU 0 available. No arguments. Fail if either capacity
# decision is wrong or setup creates worker files before confirmation.
set -euo pipefail
[[ $# == 0 && -x ./install-worker.sh ]]
log=$(mktemp)
trap 'rm -f "$log"' EXIT

# No arguments. Require an untouched account before and after each trial.
check_untouched() {
    local item
    for item in .lima .local/bin/gitterup .local/share/gitterup .config/systemd/user/gitterup-worker.service; do
        [[ ! -e "$HOME/$item" && ! -L "$HOME/$item" ]]
    done
}

check_untouched
# Use a small temporary filesystem when available. Do not fill a real disk.
if [[ -w /dev/shm && $(df -B1 --output=avail /dev/shm | tail -1) -lt 25769803776 ]]; then
    small=$(mktemp -d /dev/shm/gu.XXXXXX)
    if HOME="$small" ./install-worker.sh --check >"$log" 2>&1; then exit 1; fi
    grep -q "Free at least .* more GiB" "$log"
    rmdir "$small"
    echo "Low disk space stopped setup and the alternate home folder stayed empty."
fi
for action in --check ""; do
    args=()
    if [[ -n "$action" ]]; then args+=("$action"); fi
    if taskset -c 0,1 ./install-worker.sh "${args[@]}" </dev/null >"$log" 2>&1; then
        echo "Accepted two cores." >&2
        exit 1
    fi
    grep -q '2 cores' "$log"
    grep -q 'at least four processor cores' "$log"
    if grep -q 'Updating the Ubuntu package list' "$log"; then exit 1; fi
    check_untouched
done
echo "Both setup and --check rejected two cores before changing the account."
./install-worker.sh --check </dev/null | tee "$log"
grep -q 'Host checks passed' "$log"
check_untouched
if printf 'n\n' | ./install-worker.sh >"$log" 2>&1; then exit 1; fi
grep -q 'Stopped.' "$log"
check_untouched
echo "Readiness passed. Declining preparation left the account unchanged."
