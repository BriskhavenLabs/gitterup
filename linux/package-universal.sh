#!/usr/bin/env bash
# Build both Ubuntu workers into one archive at the supplied new output path.
# Requires Docker with ARM64 and x64 build support. Fail on a missing or wrong
# executable, any build error or an existing output. Leave no partial archive.
set -euo pipefail
[[ $# == 1 && ! -e "$1" && ! -L "$1" ]] || {
    echo "Choose a new output file for the Ubuntu installer." >&2
    exit 1
}
output=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cd "$(dirname "$0")/.."
temp=$(mktemp -d "$(dirname "$output")/ubuntu.XXXXXXXX")
trap 'rm -rf "$temp"' EXIT
# Use the same allowlist and processor checks as the Compose dashboard.
docker buildx build --target ubuntu-installer --output "type=local,dest=$temp" .
ln "$temp/universal.tar.gz" "$output"
