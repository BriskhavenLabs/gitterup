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
folder="$temp/gitterup-worker"
mkdir -p "$folder/bin/aarch64" "$folder/bin/x86_64"
docker buildx build --platform linux/arm64,linux/amd64 --target linux-worker \
    --output "type=local,dest=$temp/build" .
for cpu in arm64 amd64; do
    src="$temp/build/linux_$cpu"
    case "$cpu" in
        arm64) arch=aarch64; machine=183 ;;
        amd64) arch=x86_64; machine=62 ;;
    esac
    [[ $(od -An -tu2 -j18 -N2 "$src/gitterup" | tr -d ' ') == "$machine" ]] || {
        echo "Unexpected processor for $arch." >&2
        exit 1
    }
    install -m 755 "$src/gitterup" "$folder/bin/$arch/gitterup"
    cmp "$src/install-worker.sh" linux/install-worker.sh
    cmp "$src/gitterup-worker.service" linux/gitterup-worker.service
done
install -m 755 linux/install-worker.sh "$folder/"
install -m 644 linux/gitterup-worker.service "$folder/"
# Keep host account names and platform-specific metadata out of the package.
if [[ $(tar --version) == *bsdtar* ]]; then
    owner=(--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-acls --no-fflags)
else
    owner=(--owner=0 --group=0 --numeric-owner)
fi
COPYFILE_DISABLE=1 tar --format=ustar "${owner[@]}" -C "$temp" -czf "$temp/worker.tar.gz" gitterup-worker
ln "$temp/worker.tar.gz" "$output"
