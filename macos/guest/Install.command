#!/bin/bash
# Run inside the offline setup guest from the supplied disk as an administrator.
# Ask for a dedicated standard account. Install a startup check without replacing
# files. Exit nonzero if the guest, account, privileges or files are unsuitable.
set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
if [[ $(sysctl -n hw.model) != VirtualMac* || $EUID == 0 ]]; then
  echo "Run this only from an administrator account inside the setup guest."
  exit 1
fi
cd "$(dirname "$0")"
read -r -p 'Short name of the separate standard account for checks: ' account
if [[ ! $account =~ ^[a-z][a-z0-9_]{0,30}$ ]] ||
   ! dscl . -read "/Users/$account" UniqueID >/dev/null ||
   [[ $(id -u "$account") -lt 501 ]] || [[ " $(id -G "$account") " == *" 80 "* ]]; then
  echo "Choose a local standard account. Do not use your administrator account."
  exit 1
fi
echo "At boot this user will test a temporary folder and, if Apple Command Line Tools"
echo "are installed, compile and run a fixed C sample. Only a status goes to the host."
read -r -p 'Install the check inside this guest? [y/N] ' reply
[[ $reply == y || $reply == Y ]] || exit 1
directory="/Library/Application Support/GitterUpLab"
plist=/Library/LaunchDaemons/local.gitterup.workspace.plist
if [[ -e $plist || -L $plist || -e $directory || -L $directory ]]; then
  echo "A previous installation exists. Check it before continuing."
  exit 1
fi
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
# Copy only program bytes. The mounted disk can add Finder metadata.
cat probe >"$stage/probe"
chmod 755 "$stage/probe"
codesign --verify --strict "$stage/probe"
cat >"$stage/service.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>local.gitterup.workspace</string>
<key>UserName</key><string>$account</string>
<key>ProgramArguments</key><array><string>$directory/probe</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
PLIST
plutil -lint "$stage/service.plist"
sudo mkdir -m 755 "$directory"
sudo install -o root -g wheel -m 755 "$stage/probe" "$directory/probe"
sudo install -o root -g wheel -m 644 "$stage/service.plist" "$plist"
echo "Installed. Shut down macOS from the guest’s Apple menu."
