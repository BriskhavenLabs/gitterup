#!/bin/bash
# Build and verify a local Apple Silicon preview. Use --with-ubuntu to bundle both Linux
# workers using Docker. No publication,
# login items or signing account. Exit on any build, packaging or test error.
set -euo pipefail
cd "$(dirname "$0")"
[[ $# == 0 || ( $# == 1 && "$1" == --with-ubuntu ) ]] || {
  echo "Usage: bash desktop/package-macos.sh [--with-ubuntu]" >&2
  exit 1
}
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || {
  echo "Build the Mac preview on Apple Silicon." >&2
  exit 1
}
(
  cd ../ui
  npm ci --no-fund --no-audit
  npm run check
  npm run build
)
(cd .. && cargo build --locked --release)
npm ci --no-fund --no-audit
npm run build

# Stage only the application. Keep machine data and working files outside the image.
folder=target/release/bundle
temp=$(mktemp -d "$folder/preview.XXXXXXXX")
mount="$PWD/$temp/mounted"
mounted=false
cleanup_preview() {
  if [[ $mounted == true ]]; then
    hdiutil detach "$mount" -quiet || {
      echo "Close files on the preview disk and eject it. Staging files remain in $temp." >&2
      return
    }
  fi
  rm -rf "$temp"
}
trap cleanup_preview EXIT
installer=gitterup-ubuntu.tar.gz
resource="$folder/macos/GitterUp.app/Contents/Resources/$installer"
if [[ ${1:-} == --with-ubuntu ]]; then
  bash ../linux/package-universal.sh "$temp/$installer"
  install -m 644 "$temp/$installer" "$resource"
elif [[ -e "$resource" ]]; then
  echo "Unexpected Ubuntu installer in this build. Rebuild in a clean output directory." >&2
  exit 1
fi
mkdir "$temp/disk" "$mount"
app="$temp/disk/GitterUp.app"
ditto "$folder/macos/GitterUp.app" "$app"
ln -s /Applications "$temp/disk/Applications"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
cmp ../target/release/gitterup "$app/Contents/Resources/gitterup"
lipo "$app/Contents/MacOS/gitterup-desktop" -verify_arch arm64
lipo "$app/Contents/Resources/gitterup" -verify_arch arm64
image="$temp/preview.dmg"
hdiutil create -quiet -volname GitterUp -format UDZO -fs HFS+ -srcfolder "$temp/disk" "$image"
hdiutil verify -quiet "$image"
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$mount" "$image"
mounted=true
[[ $(readlink "$mount/Applications") == /Applications ]]
# Simulate dragging the app to a fresh folder, leaving installed copies alone.
ditto "$mount/GitterUp.app" "$temp/Applications/GitterUp.app"
hdiutil detach -quiet "$mount"
mounted=false
copy="$temp/Applications/GitterUp.app"
codesign --verify --deep --strict "$copy"
cmp ../target/release/gitterup "$copy/Contents/Resources/gitterup"
if [[ ${1:-} == --with-ubuntu ]]; then
  cmp "$temp/$installer" "$copy/Contents/Resources/$installer"
fi
"$copy/Contents/Resources/gitterup" --version
node check-reconnect.mjs "$copy"

# Keep previous previews. Each image gets its own checksum and directory.
output=$(mktemp -d "$folder/GitterUp.XXXXXXXX")
name=GitterUp-preview-arm64.dmg
mv "$image" "$output/$name"
(cd "$output" && shasum -a 256 "$name" > "$name.sha256" && shasum -a 256 -c "$name.sha256")
echo "Local preview only. This app has an ad hoc signature and has not been notarized."
echo "$PWD/$output/$name"
