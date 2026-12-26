#!/bin/sh
# After building the helper, check the setup disk without opening a window.
# Takes no arguments. Exit nonzero for unexpected files, permissions or signature.
set -eu
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
mkdir "$stage/mount"
cleanup() {
    # Never recurse into an attached image if removal failed.
    hdiutil detach -quiet "$stage/mount" || return 1
    rm -f "$stage/probe"
    rmdir "$stage/mount" "$stage"
}
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$stage/mount" target/guest-tools.iso
trap cleanup EXIT
test "$(ls -A "$stage/mount")" = "$(printf 'Install.command\nprobe')"
test -x "$stage/mount/Install.command"
cmp "$stage/mount/Install.command" macos/guest/Install.command
bash -n "$stage/mount/Install.command"
cat "$stage/mount/probe" >"$stage/probe"
chmod 755 "$stage/probe"
codesign --verify --strict "$stage/probe"
echo "Read-only setup disk has the expected installer and signed probe."
