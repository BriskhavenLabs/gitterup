#!/usr/bin/env bash
# Run in an extracted universal worker folder on a disposable Ubuntu account
# with systemd and no installed worker service. Uses a temporary home and a
# local manager with a dummy credential. Exit nonzero on a wrong status or
# timeout. Never register a permanent service or request a GitHub job.
set -euo pipefail
umask 077
unset GH_TOKEN GITHUB_TOKEN GITTERUP_PROJECT GITTERUP_GH_USER GITTERUP_DATA GITTERUP_IMAGE
unit=gitterup-worker.service
[[ $(systemctl --user show "$unit" -p LoadState --value) == not-found ]] ||
    { echo "Use a test account without a worker service." >&2; exit 1; }
root=$(mktemp -d)
manager=""
started=false
# Stop only the temporary processes launched here before removing test files.
cleanup() {
    if [[ -n "$manager" ]]; then
        kill "$manager" 2>/dev/null || true
        wait "$manager" || true
    fi
    if $started; then systemctl --user stop "$unit"; fi
    rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -p "$root/.local/bin"
app="$root/.local/bin/gitterup"
data="$root/.local/share/gitterup"
install -m 700 "bin/$(uname -m)/gitterup" "$app"
# Look for the expected exit code and message within 30 seconds. Arguments
# are the numeric exit code and a fixed substring from the installer.
expect() {
    local code i
    for ((i=0;i<30;i++)); do
        code=0
        HOME="$root" ./install-worker.sh --status >"$root/result" || code=$?
        if [[ $code == "$1" ]] && grep -Fq "$2" "$root/result"; then
            head -1 "$root/result"
            return 0
        fi
        sleep 1
    done
    cat "$root/result" >&2
    return 1
}
# Start the temporary manager on loopback. No arguments. The next status
# check fails if this process cannot establish the paired session.
start_manager() {
    GH_TOKEN=offline GITTERUP_PROJECT=example/project "$app" --data "$root/manager" serve --manager-only --port 0 >"$root/log" 2>&1 &
    manager=$!
}
expect 2 'not paired'
address=$(python3 -c 'import socket
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    print("127.0.0.1",s.getsockname()[1],sep=":")')
"$app" --data "$root/manager" invite --listen "$address" --name Trial |
    "$app" --data "$data" join
expect 2 'stopped or still starting'
systemd-run --user --quiet --collect --unit="$unit" --property=Type=exec \
    --property='UnsetEnvironment=GH_TOKEN GITHUB_TOKEN GITTERUP_PROJECT GITTERUP_GH_USER GITTERUP_DATA GITTERUP_IMAGE' \
    "$app" --data "$data" agent
started=true
expect 2 'Connection not confirmed'
start_manager
expect 0 'Connected to the GitterUp manager'
kill "$manager"
wait "$manager" || true
manager=""
expect 2 'Connection not confirmed'
start_manager
expect 0 'Connected to the GitterUp manager'
systemctl --user restart "$unit"
expect 0 'Connected to the GitterUp manager'
systemctl --user stop "$unit"
started=false
expect 2 'stopped or still starting'
