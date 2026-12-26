#!/usr/bin/env bash
# Prepare one Ubuntu worker, pair it and start a per-user login service.
# Run beside the bundled gitterup executable without arguments to install,
# --check for a read-only readiness report, --status to check the connection, --update or --rollback to switch versions, or --disconnect to retire an idle worker. Stop on a
# missing prerequisite, unconfirmed change, failed check or service error.
set -euo pipefail
umask 077
unset GH_TOKEN GITHUB_TOKEN GITTERUP_PROJECT GITTERUP_GH_USER GITTERUP_DATA GITTERUP_IMAGE LIMA_HOME
export PATH="$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin"
source_dir=$(cd -- "$(dirname -- "$0")" && pwd)
app="$HOME/.local/bin/gitterup"
data="$HOME/.local/share/gitterup"
unit="$HOME/.config/systemd/user/gitterup-worker.service"

stop() { echo "$*" >&2; exit 1; }
confirm() {
    local answer
    read -r -p "$1 [y/N] " answer
    [[ "$answer" == y || "$answer" == Y ]] || stop "Stopped."
}

[[ "$EUID" != 0 ]] || stop "Run this as your regular login user."
# shellcheck disable=SC1091
source /etc/os-release
[[ "$ID" == ubuntu && "$VERSION_ID" == 24.04 ]] ||
    stop "This preview requires Ubuntu 24.04."
arch=$(uname -m)
case "$arch" in
    aarch64)
        packages=(qemu-system-arm qemu-efi-aarch64)
        firmware=/usr/share/AAVMF/AAVMF_CODE.fd
        digest=7e295d243d9b9439fa05628500daff4371a6861cc7e995ac4af4a0781f736cc6
        machine=183 ;;
    x86_64)
        packages=(qemu-system-x86 ovmf)
        firmware=/usr/share/OVMF/OVMF_CODE_4M.fd
        digest=cc8ba97f1c801b899f7c9eda9919dfc4ce4fa2c140c53e5add15aa2d0a1936f9
        machine=62 ;;
    *) stop "Use an ARM64 or x64 computer." ;;
esac
# Single-processor packages keep the original layout. A universal archive
# must have a matching binary, even if the folder contains older files.
binary="$source_dir/gitterup"
if [[ -d "$source_dir/bin" ]]; then
    binary="$source_dir/bin/$arch/gitterup"
fi
[[ -x "$binary" ]] || stop "Keep the installer and gitterup together."
# Check the executable's ELF machine field before changing this account.
[[ $(od -An -tu2 -j18 -N2 "$binary" | tr -d ' ') == "$machine" ]] ||
    stop "Download the worker for $arch and try again."

[[ ! -e "$data/project.json" && ! -e "$data/app.json" && ! -e "$data/manager-link.json" && ! -e "$data/paired-workers" ]] || stop "This account already manages projects."
[[ ! -L "$app" && ! -L "$unit" ]] || stop "An existing symbolic link needs review."
# Return success if any required Ubuntu tool or firmware is missing.
# No arguments. Inspect paths only, without installing or starting tools.
needs_packages() {
    ! command -v "qemu-system-$arch" >/dev/null || ! command -v qemu-img >/dev/null ||
    ! command -v ssh >/dev/null || ! command -v jq >/dev/null || ! command -v curl >/dev/null ||
    [[ ! -f /usr/lib/ipxe/qemu/efi-virtio.rom || ! -f "$firmware" ]]
}

# Report capacity and missing host prerequisites. No arguments. Return
# failure for blockers and leave fixable permission and package changes
# to the consent prompts in the installer.
check_host() {
    local ready=0
    "$binary" preflight --resources || ready=1
    if [[ ! -c /dev/kvm ]]; then
        echo "Enable virtualization before continuing. This computer needs /dev/kvm." >&2
        ready=1
    elif [[ ! -r /dev/kvm || ! -w /dev/kvm ]]; then
        echo "Setup needs permission to use virtualization. You may need to sign in again."
    fi
    if needs_packages; then
        echo "Setup will ask to install missing Ubuntu packages using sudo."
    fi
    if ! command -v limactl >/dev/null; then
        echo "Setup will ask to download Lima for this user."
    fi
    return "$ready"
}

if [[ $# == 1 && $1 == --check ]]; then
    echo "Checking this computer without installing anything."
    check_host || exit 1
    systemctl --user show-environment >/dev/null || stop "Sign in to a session with a user service manager."
    echo "Host checks passed. Run ./install-worker.sh to continue setup."
    exit 0
fi
systemctl --user show-environment >/dev/null || stop "Sign in to a session with a user service manager."
# Check the user service's actual process and readiness marker. No arguments.
# Return failure when the running worker is missing, stale or not yet ready.
worker_ready() {
    local pid
    pid=$(systemctl --user show -p MainPID --value gitterup-worker.service) || return 1
    [[ "$pid" =~ ^[1-9][0-9]*$ && -f "$data/service.ready" &&
       "$(<"$data/service.ready")" == "worker $pid" &&
       "/proc/$pid/exe" -ef "$app" ]] &&
        systemctl --user is-active --quiet gitterup-worker.service
}

# Check the session lock held after the first authenticated heartbeat.
# No arguments. Succeed only when the running service owns this marker.
worker_connected() {
    local code=0
    worker_ready || return 1
    flock -s -n -E 23 8 8<"$data/service.ready" || code=$?
    [[ "$code" == 23 ]] && worker_ready
}

# Print connection guidance without changing the service. Optional argument
# is the number of half-second intervals to wait. Return 2 if unconfirmed.
show_connection() {
    local i
    for ((i=0; i<${1:-0}; i++)); do
        if worker_connected; then break; fi
        sleep 0.5
    done
    if worker_connected; then
        echo "Connected to the GitterUp manager."
        if [[ -e "$data/assigned-guest" ]]; then
            echo "A check or cleanup is in progress."
        fi
        return 0
    fi
    if worker_ready; then
        echo "Worker running. Connection not confirmed."
        echo "Check that the manager is running and reachable. Older workers only report their connection on the dashboard."
    else
        echo "Worker service is stopped or still starting."
        echo "Check systemctl --user status gitterup-worker.service."
    fi
    return 2
}

if [[ $# == 1 && $1 == --status ]]; then
    if [[ ! -f "$data/worker-link.json" ]]; then
        echo "This computer is not paired. Run ./install-worker.sh to connect it."
        exit 2
    fi
    show_connection
    exit 0
fi

# Offer automatic startup on a dedicated Ubuntu host. Takes no arguments.
# Keep login startup on a declined or unavailable prompt. Report failures
# separately so an optional system change never hides a successful pairing.
offer_boot_start() {
    local answer account
    account=$(id -un)
    if [[ $(loginctl show-user "$account" -p Linger --value 2>/dev/null) == yes ]]; then
        echo "This account already starts services at boot and keeps them running after sign-out."
        return 0
    fi
    echo "By default this worker may stop when you sign out."
    if [[ ! -t 0 ]]; then
        echo "For startup at boot, run ./install-worker.sh again in a terminal."
        return 0
    fi
    echo "On a dedicated computer, Ubuntu can start ALL your user services at boot"
    echo "and keep them running after sign-out. This affects more than GitterUp."
    if ! read -r -p "Enable that for this account using sudo? [y/N] " answer ||
        [[ "$answer" != y && "$answer" != Y ]]; then
        echo "Kept the current login settings."
        return 0
    fi
    if sudo loginctl enable-linger "$account" &&
        [[ $(loginctl show-user "$account" -p Linger --value) == yes ]]; then
        echo "Startup at boot enabled. Disconnecting the worker leaves this account setting in place."
        printf 'To undo it for all your services, run sudo loginctl disable-linger %q\n' "$account"
    else
        echo "Could not verify startup at boot. Run ./install-worker.sh again to check." >&2
    fi
}

# Start the installed executable and wait for it to load the pairing.
# No arguments. Fail after 20 seconds or if the service cannot start.
start_worker() {
    systemctl --user reset-failed gitterup-worker.service || return 1
    systemctl --user start gitterup-worker.service || return 1
    wait_for_worker
}

# Wait for the service to load the worker identity. Takes no arguments.
# Return failure if the running executable never reports readiness.
wait_for_worker() {
    local i
    for ((i=0; i<40; i++)); do
        if worker_ready; then return 0; fi
        sleep 0.5
    done
    return 1
}

# Recover the preserved executable after an interrupted or rejected switch.
# Called on exit while holding the update lock. Keep backups even on failure.
restore_worker() {
    trap - EXIT HUP INT TERM
    echo "The switch failed. Restoring the previous worker." >&2
    if systemctl --user stop gitterup-worker.service &&
        install -m 700 "$backup/gitterup" "$stage" &&
        mv -fT "$stage" "$app" && start_worker; then
        echo "Previous worker restored. Check its connection before resuming." >&2
    else
        echo "Recovery needs attention. Keep the worker paused. Backup: $backup" >&2
    fi
    exit 1
}

# Replace only the executable of an idle, running, paired worker. Accept
# --update or --rollback. Exit without a switch if checks or confirmation fail.
switch_worker() {
    local candidate="$binary" previous version
    [[ -f "$app" && -f "$data/worker-link.json" && ! -L "$data/worker-link.json" ]] ||
        stop "Start a paired worker before changing versions."
    cmp -s "$source_dir/gitterup-worker.service" "$unit" ||
        stop "Existing service settings differ. They were left unchanged."
    [[ $(systemctl --user show -p FragmentPath --value gitterup-worker.service) == "$unit" &&
       -z $(systemctl --user show -p DropInPaths --value gitterup-worker.service) ]] ||
        stop "Custom service settings need review."
    echo "First pause this computer on the manager and wait for cleanup."
    confirm "Switch worker versions and restart the service now?"
    exec 9>>"$data/upgrade.lock"
    flock -n 9 || stop "A check or update is starting. Try again later."
    [[ ! -e "$data/assigned-guest" && ! -e "$data/setup-guest" && ! -e "$data/disconnecting" ]] ||
        stop "Wait for checks and cleanup to finish before switching versions."
    worker_ready || stop "Start the installed worker and wait for it to become ready."
    if [[ "$1" == --rollback ]]; then
        [[ -f "$data/previous-worker" && ! -L "$data/previous-worker" ]] ||
            stop "No previous worker is saved."
        previous=$(<"$data/previous-worker")
        [[ "$previous" =~ ^quarantine-[0-9]{4}-[0-9]{2}-[0-9]{2}-[[:alnum:]]{6}$ &&
           ! -L "$data/$previous" ]] || stop "Invalid backup location."
        candidate="$data/$previous/gitterup"
    fi
    [[ -f "$candidate" && -x "$candidate" && ! -L "$candidate" ]] ||
        stop "Worker executable is unavailable."
    if cmp -s "$app" "$candidate"; then
        echo "Already using this worker."
        return
    fi
    backup=$(mktemp -d "$data/quarantine-$(date +%F)-XXXXXX")
    echo "Previous worker executable from $app before $1. Pairing and images remain in place." > "$backup/README.md"
    install -m 700 "$app" "$backup/gitterup"
    stage=$(mktemp "$HOME/.local/bin/.gitterup-XXXXXX")
    trap 'rm -f "$stage"' EXIT
    install -m 700 "$candidate" "$stage"
    version=$("$stage" --version) || stop "The replacement failed its version check."
    [[ "$version" == "gitterup "* ]] || stop "The replacement is not a GitterUp executable."
    printf '%s\n' "${backup##*/}" > "$backup/previous-worker"
    trap restore_worker EXIT
    trap 'exit 1' HUP INT TERM
    systemctl --user stop gitterup-worker.service
    mv -fT "$stage" "$app"
    start_worker || stop "The new worker did not start."
    mv -fT "$backup/previous-worker" "$data/previous-worker"
    trap - EXIT HUP INT TERM
    echo "Worker restarted."
    show_connection 20 || echo "Keep the worker paused until you verify the connection on the dashboard."
}

if [[ $# == 1 && ( $1 == --update || $1 == --rollback ) ]]; then
    switch_worker "$1"
    exit 0
fi
# Replace a disconnected worker only after explicit confirmation. No arguments.
# Preserve the old file and fail before replacement on a busy or unrecognized setup.
replace_disconnected() (
    local saved stage version
    [[ -d "$data" && ! -L "$data" && -f "$app" && ! -L "$app" &&
       -f "$data/manager.lock" && ! -L "$data/manager.lock" && ! -L "$data/upgrade.lock" ]] ||
        stop "An existing installation needs review. No executable was replaced."
    exec 8>>"$data/manager.lock"
    flock -n 8 || stop "Close the running worker or setup before trying again."
    exec 9>>"$data/upgrade.lock"
    flock -n 9 || stop "A check or update is starting. Try again later."
    for marker in worker-link.json manager-link.json paired-workers project.json app.json assigned-guest setup-guest disconnecting; do
        [[ ! -e "$data/$marker" && ! -L "$data/$marker" ]] ||
            stop "Finish cleanup or check the current pairing before replacing this worker."
    done
    [[ $(systemctl --user show -p ActiveState --value gitterup-worker.service) == inactive ]] ||
        stop "Wait for the worker service to stop."
    if [[ -e "$unit" ]]; then
        [[ ! -L "$unit" && $(systemctl --user show -p UnitFileState --value gitterup-worker.service) == disabled &&
           $(systemctl --user show -p FragmentPath --value gitterup-worker.service) == "$unit" &&
           -z $(systemctl --user show -p DropInPaths --value gitterup-worker.service) ]] ||
            stop "An existing service needs review. No executable was replaced."
        cmp -s "$source_dir/gitterup-worker.service" "$unit" ||
            stop "An existing service needs review. No executable was replaced."
    else
        [[ ! -L "$unit" && $(systemctl --user show -p LoadState --value gitterup-worker.service) == not-found ]] ||
            stop "An existing service needs review. No executable was replaced."
    fi
    echo "This computer is disconnected. Setup will save the old program and install this version."
    confirm "Replace the disconnected worker and continue setup?"
    stage=$(mktemp "$HOME/.local/bin/.gitterup-XXXXXX")
    trap 'rm -f "$stage"' EXIT
    install -m 700 "$binary" "$stage"
    version=$("$stage" --version) || stop "The replacement failed its version check."
    [[ "$version" == "gitterup "* ]] || stop "The replacement is not a GitterUp executable."
    saved=$(mktemp -d "$data/quarantine-$(date +%F)-XXXXXX")
    echo "Disconnected worker from $app before installing a different version." > "$saved/README.md"
    install -m 700 "$app" "$saved/gitterup"
    mv -fT "$stage" "$app"
    echo "Previous program saved in $saved."
)
replace=false
if [[ -e "$app" ]] && ! cmp -s "$app" "$binary"; then
    if [[ $# != 0 || -e "$data/worker-link.json" || -L "$data/worker-link.json" ]]; then
        stop "Another version is installed. Use --update on a paired worker."
    fi
    replace=true
fi
if [[ $# == 1 && $1 == --disconnect ]]; then
    [[ -f "$data/worker-link.json" && ! -L "$data/worker-link.json" ]] ||
        stop "No paired worker found."
    if [[ -e "$unit" ]]; then
        cmp -s "$source_dir/gitterup-worker.service" "$unit" ||
            stop "Existing service settings differ. They were left unchanged."
    fi
    echo "First remove this computer on the manager to revoke access."
    echo "This stops login startup and saves the old private pairing separately."
    confirm "Disconnect this worker?"
    # The worker takes a shared lock when accepting a check. Hold the exclusive
    # lock from the idle check until the service stops and the key moves.
    exec 9>>"$data/upgrade.lock"
    flock -n 9 || stop "A check or update is starting. Try again later."
    [[ ! -e "$data/assigned-guest" && ! -e "$data/setup-guest" ]] ||
        stop "Wait for checks and cleanup to finish before disconnecting."
    if [[ -e "$unit" ]]; then
        systemctl --user disable --now gitterup-worker.service
    fi
    if systemctl --user is-active --quiet gitterup-worker.service; then
        stop "Worker is still running. Pairing was left unchanged."
    fi
    backup=$(mktemp -d "$data/quarantine-$(date +%F)-XXXXXX")
    echo "Private worker-link.json from the parent folder, saved when disconnecting this worker." > "$backup/README.md"
    mv "$data/worker-link.json" "$backup/worker-link.json"
    echo "Disconnected. Run the installer again to join another manager."
    exit 0
fi
[[ $# == 0 ]] || stop "Run without arguments to install, or use --check, --status, --update, --rollback or --disconnect."
if systemctl --user is-active --quiet gitterup-worker.service; then
    wait_for_worker || stop "The worker service is not ready. Check the service log."
    offer_boot_start
    show_connection || echo "Run ./install-worker.sh --status to check again."
    exit 0
fi

# Let an interrupted setup reclaim its temporary disk before enforcing
# the free space threshold. This is the only path that can skip the preview.
if [[ -f "$data/setup-guest" && -x "$app" ]] && ! $replace; then
    echo "Setup will retry cleanup before checking available space."
else
    check_host || exit 1
fi
echo "This computer will run trusted checks in disposable Ubuntu virtual machines."
echo "Each check uses 3 cores and 5 GiB of memory."
echo "Keep your GitHub credentials on the manager."
confirm "Prepare this worker?"
if needs_packages; then
    confirm "Install QEMU, firmware, SSH, jq, curl and certificates through Ubuntu using sudo?"
    echo "Updating the Ubuntu package list…"
    sudo apt-get -qq update
    echo "Installing tools for a headless worker. This may take a few minutes…"
    # Preserve errors and password prompts. Keep routine package messages out
    # of the pairing instructions and show recent details on failure.
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    if ! { sudo apt-get install -y --no-install-recommends "${packages[@]}" \
        qemu-utils ipxe-qemu jq curl ca-certificates openssh-client; } >"$log"; then
        tail -n 12 "$log" >&2
        stop "Ubuntu could not install the worker tools. Resolve the error and run setup again."
    fi
    grep -E 'newly installed|additional disk space' "$log" || true
    rm -f "$log"
    trap - EXIT
fi
if [[ ! -r /dev/kvm || ! -w /dev/kvm ]]; then
    if ! id -Gn "$(id -un)" | tr ' ' '\n' | grep -Fx kvm >/dev/null; then
        confirm "Allow this user to create virtual machines by joining the kvm group using sudo?"
        sudo usermod -aG kvm "$(id -un)"
    fi
    stop "Access is pending. Sign out of all sessions and sign back in, or restart Ubuntu. Then run ./install-worker.sh again."
fi
# A new shell can have access while a long-running user service manager
# still has the old groups. Check both before preparing the base image.
if ! systemd-run --user --wait --quiet --pipe /bin/sh -c 'test -r /dev/kvm && test -w /dev/kvm' </dev/null; then
    stop "The background service cannot use virtualization yet. Restart Ubuntu and run ./install-worker.sh again."
fi
if ! command -v limactl >/dev/null; then
    confirm "Download and verify Lima 2.3.0 for this user?"
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp/lima.tgz"; rmdir "$tmp"' EXIT
    echo "Downloading Lima and verifying the download…"
    curl -fsSL --retry 3 "https://github.com/lima-vm/lima/releases/download/v2.3.0/lima-2.3.0-Linux-$arch.tar.gz" -o "$tmp/lima.tgz"
    echo "$digest  $tmp/lima.tgz" | sha256sum -c --status - || stop "Lima did not match the expected checksum."
    mkdir -p "$HOME/.local"
    tar --keep-old-files -xzf "$tmp/lima.tgz" -C "$HOME/.local"
    rm -f "$tmp/lima.tgz"
    rmdir "$tmp"
    trap - EXIT
fi

mkdir -p "$HOME/.local/bin" "$data" "$(dirname "$unit")"
if $replace; then replace_disconnected; fi
if [[ ! -e "$app" ]]; then install -m 700 "$binary" "$app"; fi
echo "Preparing a clean build computer. The first download and test can take several minutes."
# Stream simple milestones. Keep the full diagnostic output private and
# temporary, showing the last few lines only if preparation fails.
log=$(mktemp)
trap 'rm -f "$log"' EXIT
if ! "$app" --data "$data" preflight --prepare 2>&1 | tee "$log" | sed -un '
    /Downloading the image/c Downloading Ubuntu…
    /Starting QEMU/c Starting Ubuntu…
    /^Installing build tools…$/p
    /^Starting a temporary computer…$/p
    /^Running the sample build…$/p
    /^Removing the temporary computer…$/p
    /Linux image ready/c Checking the new image…
'; then
    tail -n 10 "$log" >&2
    stop "Preparation stopped. Resolve the error above and run ./install-worker.sh again."
fi
rm -f "$log"
trap - EXIT
echo "Build computer verified."
if [[ ! -f "$data/worker-link.json" ]]; then
    echo "On the manager choose Add computer, then Create code."
    read -r -p "Name for this computer: " name
    read -r -p "Manager address with port (blank to search): " address
    read -r -s -p "Pairing code: " code
    echo
    echo "Confirm the computer name on the manager."
    printf '%s\n' "$code" | jq -Rn --arg name "$name" --arg address "$address" \
        '{name:$name,address:(if $address=="" then null else $address end),code:(input|gsub(" ";""))}' |
        "$app" --data "$data" enroll | jq -r '"Paired with " + .manager'
    unset code
fi
confirm "Start the worker now and at each login?"
if [[ -e "$unit" ]]; then
    cmp -s "$source_dir/gitterup-worker.service" "$unit" || stop "Existing service settings differ. They were left unchanged."
else
    install -m 600 "$source_dir/gitterup-worker.service" "$unit"
fi
systemctl --user daemon-reload
systemctl --user enable --now gitterup-worker.service
wait_for_worker || stop "The worker did not finish starting. Check the service log."
offer_boot_start
if show_connection 20; then
    echo "On the dashboard, allow this computer for your project and run a machine check."
else
    echo "Run ./install-worker.sh --status to check again."
fi
