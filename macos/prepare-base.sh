#!/usr/bin/env bash
# Hands-free macOS ARM64 base VM builder for GitterUp using Tart.
#
# Pulls a pre-provisioned Apple Silicon macOS OCI base image (default:
# ghcr.io/cirruslabs/macos-tahoe-base:latest), clones it into a local Tart VM
# (default: gitterup-macos-base), installs the official GitHub Actions macOS
# ARM64 runner into $HOME/actions-runner inside the guest, verifies git/curl
# and Runner.Listener, and cleanly shuts down the sealed base VM.
#
# Zero OOBE, zero Apple ID, zero manual GUI clicks.
set -euo pipefail

SOURCE="${GITTERUP_MACOS_SOURCE:-ghcr.io/cirruslabs/macos-tahoe-base:latest}"
NAME="${GITTERUP_MACOS_IMAGE:-gitterup-macos-base}"
RUNNER_VERSION=""
TIMEOUT=180
FORCE=0
TART_TOOLS_DIR="$HOME/Library/Application Support/gitterup/tools"
TART_RELEASE_URL="https://github.com/openai/tart/releases/latest/download/tart.tar.gz"

usage() {
  cat <<'EOF'
Usage: macos/prepare-base.sh [options]

Options:
  --source <oci-ref>        Base macOS OCI image (default: ghcr.io/cirruslabs/macos-tahoe-base:latest)
  --name <vm-name>          Local Tart base VM name (default: gitterup-macos-base)
  --runner-version <semver> Pin a specific GitHub Actions runner version (default: latest)
  --timeout <seconds>       Max seconds to wait for guest boot (default: 180)
  --force                   Rebuild and replace an existing local base VM
  -h, --help                Show this help text
EOF
}

progress() {
  printf '%s\n' "$1" >&2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --source)
      SOURCE="${2:?--source requires a value}"
      shift 2
      ;;
    --name)
      NAME="${2:?--name requires a value}"
      shift 2
      ;;
    --runner-version)
      RUNNER_VERSION="${2:?--runner-version requires a value}"
      shift 2
      ;;
    --timeout)
      TIMEOUT="${2:?--timeout requires a value}"
      shift 2
      ;;
    --force)
      FORCE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "macos/prepare-base.sh requires an Apple Silicon Mac (macOS arm64)." >&2
  exit 1
fi

if [[ ! "$NAME" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
  echo "Invalid VM name: $NAME" >&2
  exit 1
fi

find_tart() {
  if [[ -n "${GITTERUP_TART:-}" && -x "$GITTERUP_TART" ]]; then
    printf '%s\n' "$GITTERUP_TART"
    return 0
  fi
  local candidate
  for candidate in \
    "$TART_TOOLS_DIR/tart.app/Contents/MacOS/tart" \
    "/opt/homebrew/bin/tart" \
    "/usr/local/bin/tart"; do
    if [[ -x "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  if command -v tart >/dev/null 2>&1; then
    command -v tart
    return 0
  fi
  return 1
}

install_tart() {
  progress "Downloading Tart…"
  mkdir -p "$TART_TOOLS_DIR"
  local tmp_dir
  tmp_dir="$(mktemp -d)"
  trap 'rm -rf "$tmp_dir"' RETURN
  curl -fsSL --retry 3 "$TART_RELEASE_URL" -o "$tmp_dir/tart.tar.gz"
  tar -xzf "$tmp_dir/tart.tar.gz" -C "$tmp_dir"
  if [[ ! -x "$tmp_dir/tart.app/Contents/MacOS/tart" ]]; then
    echo "Error: Downloaded Tart archive did not contain tart.app/Contents/MacOS/tart." >&2
    exit 1
  fi
  rm -rf "$TART_TOOLS_DIR/tart.app"
  mv "$tmp_dir/tart.app" "$TART_TOOLS_DIR/tart.app"
  printf '%s\n' "$TART_TOOLS_DIR/tart.app/Contents/MacOS/tart"
}

TART="$(find_tart || install_tart)"
echo "Using Tart: $TART ($("$TART" --version))"

if "$TART" list --source local -q | grep -Fxq "$NAME"; then
  if [[ "$FORCE" -ne 1 ]]; then
    if "$TART" list --source local --format json | python3 -c '
import json, sys
name = sys.argv[1]
for vm in json.load(sys.stdin):
    if vm.get("Name") == name:
        sys.exit(0 if not vm.get("Running", False) else 1)
sys.exit(2)
' "$NAME"; then
      progress "macOS build computer is already ready."
      echo "macOS base image '$NAME' is already ready."
      exit 0
    fi
    echo "Stopping running base VM '$NAME'..."
    "$TART" stop "$NAME" --timeout 60 >/dev/null 2>&1 || true
    progress "macOS build computer is already ready."
    echo "macOS base image '$NAME' is already ready."
    exit 0
  fi
fi

if ! "$TART" list --source oci -q | grep -Fxq "$SOURCE" && \
   ! "$TART" list --source local -q | grep -Fxq "$SOURCE"; then
  progress "Downloading macOS base image…"
  echo "Pulling macOS base image '$SOURCE'..."
  "$TART" pull "$SOURCE"
fi

STAGING="${NAME}-staging-$$"
echo "Cloning '$SOURCE' -> '$STAGING'..."
"$TART" clone "$SOURCE" "$STAGING"

# Configure sensible build resources bounded by host hardware.
HOST_CPUS="$(sysctl -n hw.ncpu)"
VM_CPUS=$(( HOST_CPUS / 2 ))
(( VM_CPUS < 2 )) && VM_CPUS=2
(( VM_CPUS > 4 )) && VM_CPUS=4

HOST_MEM_MB=$(( $(sysctl -n hw.memsize) / 1024 / 1024 ))
VM_MEM_MB=$(( HOST_MEM_MB / 2 ))
(( VM_MEM_MB < 4096 )) && VM_MEM_MB=4096
(( VM_MEM_MB > 8192 )) && VM_MEM_MB=8192

"$TART" set "$STAGING" --cpu "$VM_CPUS" --memory "$VM_MEM_MB"

# Resolve the GitHub Actions macOS ARM64 runner release metadata on the host.
echo "Resolving GitHub Actions macOS ARM64 runner release..."
RELEASE_META="$(
  python3 - "$RUNNER_VERSION" <<'PY'
import json, re, sys, urllib.request

pinned = sys.argv[1].strip()
url = (
    f"https://api.github.com/repos/actions/runner/releases/tags/v{pinned}"
    if pinned
    else "https://api.github.com/repos/actions/runner/releases/latest"
)
req = urllib.request.Request(
    url,
    headers={
        "Accept": "application/vnd.github+json",
        "User-Agent": "gitterup-macos-prepare",
    },
)
with urllib.request.urlopen(req, timeout=30) as resp:
    data = json.load(resp)

tag = data.get("tag_name", "").lstrip("v")
asset_name = f"actions-runner-osx-arm64-{tag}.tar.gz"
download_url = ""
digest = ""
for asset in data.get("assets", []):
    if asset.get("name") == asset_name:
        download_url = asset.get("browser_download_url", "")
        raw_digest = asset.get("digest") or ""
        if raw_digest.startswith("sha256:"):
            digest = raw_digest.split(":", 1)[1].strip()
        break

if not digest:
    body = data.get("body") or ""
    m = re.search(rf"([0-9a-fA-F]{{64}})\s+{re.escape(asset_name)}", body)
    if m:
        digest = m.group(1).lower()

if not download_url:
    raise SystemExit(f"Could not find asset {asset_name} in release {tag}")

print(tag)
print(download_url)
print(digest)
PY
)"

RUNNER_TAG="$(printf '%s\n' "$RELEASE_META" | sed -n '1p')"
RUNNER_URL="$(printf '%s\n' "$RELEASE_META" | sed -n '2p')"
RUNNER_SHA="$(printf '%s\n' "$RELEASE_META" | sed -n '3p')"
echo "Runner release: v${RUNNER_TAG}"

RUN_LOG="$(mktemp -t gitterup-macos-base-run.XXXXXX.log)"
VM_PID=""

cleanup() {
  local status=$?
  if [[ -n "$VM_PID" ]] && kill -0 "$VM_PID" 2>/dev/null; then
    "$TART" stop "$STAGING" --timeout 30 >/dev/null 2>&1 || true
    wait "$VM_PID" 2>/dev/null || true
  fi
  if [[ "$status" -ne 0 ]]; then
    if "$TART" list --source local -q 2>/dev/null | grep -Fxq "$STAGING"; then
      "$TART" delete "$STAGING" >/dev/null 2>&1 || true
    fi
    echo "Base image preparation failed (log: $RUN_LOG)." >&2
    tail -n 20 "$RUN_LOG" >&2 || true
  else
    rm -f "$RUN_LOG"
  fi
}
trap cleanup EXIT

progress "Booting temporary macOS computer…"
echo "Booting '$STAGING' headlessly (${VM_CPUS} vCPU, ${VM_MEM_MB} MiB RAM)..."
"$TART" run --no-graphics --no-audio "$STAGING" >"$RUN_LOG" 2>&1 &
VM_PID=$!

DEADLINE=$(( $(date +%s) + TIMEOUT ))
READY=0
while (( $(date +%s) < DEADLINE )); do
  if ! kill -0 "$VM_PID" 2>/dev/null; then
    echo "Error: Temporary macOS computer exited before guest agent became ready." >&2
    exit 1
  fi
  if "$TART" exec "$STAGING" /usr/bin/true >/dev/null 2>&1; then
    READY=1
    break
  fi
  sleep 2
done

if [[ "$READY" -ne 1 ]]; then
  echo "Error: Timed out after ${TIMEOUT}s waiting for the temporary macOS computer to boot." >&2
  exit 1
fi

progress "Installing GitHub Actions runner…"
echo "Guest agent ready; installing GitHub Actions runner inside '$STAGING'..."
"$TART" exec -i "$STAGING" /bin/bash -s -- "$RUNNER_URL" "$RUNNER_SHA" <<'GUEST_EOF'
set -euo pipefail

RUNNER_URL="$1"
RUNNER_SHA="$2"

# Wait for outbound network connectivity inside the VM.
NET_OK=0
for _ in $(seq 1 30); do
  if curl -fsS --max-time 5 -o /dev/null https://api.github.com; then
    NET_OK=1
    break
  fi
  sleep 2
done
if [[ "$NET_OK" -ne 1 ]]; then
  echo "Guest has no outbound internet connectivity." >&2
  exit 1
fi

if ! command -v curl >/dev/null 2>&1; then
  echo "curl is missing inside the macOS guest." >&2
  exit 1
fi
if ! command -v git >/dev/null 2>&1; then
  echo "git is missing inside the macOS guest." >&2
  exit 1
fi

echo "Guest user: $(id -un) (HOME=$HOME)"
echo "macOS: $(sw_vers -productName) $(sw_vers -productVersion) ($(uname -m))"
echo "git: $(git --version)"
echo "curl: $(curl --version | head -n 1)"

TARGET_DIR="$HOME/actions-runner"
TMP_TGZ="$(mktemp -t actions-runner.XXXXXX.tar.gz)"
trap 'rm -f "$TMP_TGZ"' EXIT

rm -rf "$TARGET_DIR"
mkdir -p "$TARGET_DIR"

echo "Downloading GitHub Actions runner..."
curl -fsSL --retry 3 "$RUNNER_URL" -o "$TMP_TGZ"

if [[ -n "$RUNNER_SHA" ]]; then
  ACTUAL_SHA="$(shasum -a 256 "$TMP_TGZ" | awk '{print $1}')"
  if [[ "$ACTUAL_SHA" != "$RUNNER_SHA" ]]; then
    echo "Runner SHA-256 mismatch: expected $RUNNER_SHA, got $ACTUAL_SHA" >&2
    exit 1
  fi
  echo "Verified runner SHA-256: $ACTUAL_SHA"
fi

tar -xzf "$TMP_TGZ" -C "$TARGET_DIR"
rm -f "$TMP_TGZ"

if [[ ! -x "$TARGET_DIR/run.sh" || ! -x "$TARGET_DIR/bin/Runner.Listener" ]]; then
  echo "Runner installation incomplete in $TARGET_DIR." >&2
  exit 1
fi

VER="$("$TARGET_DIR/bin/Runner.Listener" --version | head -n 1 | tr -d '\r\n')"
if [[ ! "$VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+ ]]; then
  echo "Unexpected Runner.Listener version output: '$VER'" >&2
  exit 1
fi
echo "Installed GitHub Actions runner v$VER at $TARGET_DIR"
sync
GUEST_EOF

progress "Sealing macOS base image…"
echo "Flushing disk and shutting down '$STAGING' cleanly..."
"$TART" exec "$STAGING" /bin/sh -lc 'sync && (sudo -n shutdown -h now || true)' >/dev/null 2>&1 || true
SHUTDOWN_DEADLINE=$(( $(date +%s) + 60 ))
while kill -0 "$VM_PID" 2>/dev/null && (( $(date +%s) < SHUTDOWN_DEADLINE )); do
  sleep 2
done
if kill -0 "$VM_PID" 2>/dev/null; then
  echo "Guest did not power off within 60s; sending Tart stop..."
  "$TART" stop "$STAGING" --timeout 30 || true
fi
wait "$VM_PID" 2>/dev/null || true
VM_PID=""

if "$TART" list --source local -q | grep -Fxq "$NAME"; then
  echo "Replacing existing local VM '$NAME'..."
  "$TART" stop "$NAME" --timeout 30 >/dev/null 2>&1 || true
  "$TART" delete "$NAME"
fi
"$TART" rename "$STAGING" "$NAME"

if "$TART" list --source local --format json | python3 -c '
import json, sys
name = sys.argv[1]
vms = json.load(sys.stdin)
for vm in vms:
    if vm.get("Name") == name:
        sys.exit(0 if not vm.get("Running", False) else 1)
sys.exit(2)
' "$NAME"; then
  progress "macOS build computer is ready."
  echo "macOS base image '$NAME' is sealed, stopped, and ready for GitterUp."
else
  echo "Error: Could not verify that '$NAME' is stopped." >&2
  exit 1
fi
