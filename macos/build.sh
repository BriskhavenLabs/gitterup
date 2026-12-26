#!/bin/sh
# Build and locally sign the Apple Silicon lab executable. Takes no arguments.
# Returns zero on success and exits on missing tools or a failed signature.
set -eu
cd "$(dirname "$0")/.."
test "$(uname -m)" = arm64
mkdir -p target
sh macos/media.sh
swiftc -parse-as-library -warnings-as-errors -target arm64-apple-macos14.0 macos/GuestLab.swift macos/CompilerDisk.swift macos/Recovery.swift macos/Setup.swift macos/Workspace.swift -o target/guest-lab
codesign --force --sign - --entitlements macos/virtualization.entitlements target/guest-lab
codesign --verify --strict target/guest-lab
