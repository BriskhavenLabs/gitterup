#!/usr/bin/env bash
# Prepare one Ubuntu worker, pair it and start a per-user login service.
# Run beside the bundled gitterup executable without arguments to install,
# or pass --disconnect to retire an idle worker. Stop on a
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
[[ -x "$source_dir/gitterup" ]] || stop "Keep the installer and gitterup together."
# Check the executable's ELF machine field before changing this account.
[[ $(od -An -tu2 -j18 -N2 "$source_dir/gitterup" | tr -d ' ') == "$machine" ]] ||
    stop "Download the worker for $arch and try again."
systemctl --user show-environment >/dev/null || stop "Sign in to a session with a user service manager."
[[ ! -e "$data/project.json" && ! -e "$data/manager-link.json" ]] || stop "This account already manages projects."
[[ ! -L "$app" && ! -L "$unit" ]] || stop "An existing symbolic link needs review."
if [[ -e "$app" ]] && ! cmp -s "$app" "$source_dir/gitterup"; then
    stop "Another version is installed. It was left unchanged."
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
[[ $# == 0 ]] || stop "Run without arguments to install or use --disconnect."
if systemctl --user is-active --quiet gitterup-worker.service; then
    echo "The worker service is already running. Check its status on your manager."
    exit 0
fi

[[ -c /dev/kvm ]] || stop "Enable virtualization before continuing. This computer needs /dev/kvm."
echo "This computer will run trusted checks in disposable Ubuntu virtual machines."
echo "Setup needs 24 GiB of free space. Each check uses 3 cores and 5 GiB of memory."
echo "Keep your GitHub credentials on the manager."
confirm "Prepare this worker?"
if ! command -v "qemu-system-$arch" >/dev/null || ! command -v qemu-img >/dev/null ||
    ! command -v jq >/dev/null || ! command -v curl >/dev/null ||
    [[ ! -f /usr/lib/ipxe/qemu/efi-virtio.rom || ! -f "$firmware" ]]; then
    confirm "Install QEMU, firmware, jq, curl and certificates through Ubuntu using sudo?"
    sudo apt-get update
    sudo apt-get install -y "${packages[@]}" qemu-utils ipxe-qemu jq curl ca-certificates
fi
if [[ ! -r /dev/kvm || ! -w /dev/kvm ]]; then
    confirm "Allow this user to create virtual machines by joining the kvm group using sudo?"
    sudo usermod -aG kvm "$(id -un)"
    stop "Sign out and back in, then run the installer again."
fi
if ! command -v limactl >/dev/null; then
    confirm "Download and verify Lima 2.3.0 for this user?"
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp/lima.tgz"; rmdir "$tmp"' EXIT
    curl -fsSL --retry 3 "https://github.com/lima-vm/lima/releases/download/v2.3.0/lima-2.3.0-Linux-$arch.tar.gz" -o "$tmp/lima.tgz"
    echo "$digest  $tmp/lima.tgz" | sha256sum -c -
    mkdir -p "$HOME/.local"
    tar --keep-old-files -xzf "$tmp/lima.tgz" -C "$HOME/.local"
fi

mkdir -p "$HOME/.local/bin" "$data" "$(dirname "$unit")"
if [[ ! -e "$app" ]]; then install -m 700 "$source_dir/gitterup" "$app"; fi
"$app" --data "$data" preflight --prepare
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
sleep 2
systemctl --user is-active --quiet gitterup-worker.service || stop "The worker did not start. Check the service log."
echo "Worker started. Check the connection on the manager and run a machine check."
