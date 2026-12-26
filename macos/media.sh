#!/bin/sh
# Build an offline read-only setup disk beside guest-lab. No arguments.
# Stop without publishing a partial disk on compile, signing or image errors.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target
stage=$(mktemp -d target/probe.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/tools"
xcrun --sdk macosx clang -arch arm64 -mmacosx-version-min=14 -Wall -Wextra -Werror macos/guest/probe.c macos/guest/build.c -o "$stage/tools/probe"
codesign --force -s - "$stage/tools/probe"
codesign --verify --strict "$stage/tools/probe"
install -m 755 macos/guest/Install.command "$stage/tools/"
hdiutil makehybrid -quiet -iso -hfs -default-volume-name GitterUpLab -o "$stage/tools.iso" "$stage/tools"
mv "$stage/tools.iso" target/guest-tools.iso
