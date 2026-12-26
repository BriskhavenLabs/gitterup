# Disposable macOS guest lab

This experiment checks whether an Apple Silicon Mac can install macOS on a virtual disk, start a disposable copy and remove it. It runs independently of the manager. Keep native Mac jobs on their existing computers. The lab has no GitHub connection or runner.

## Before starting

Use a dedicated Apple Silicon test Mac with macOS 14 or later, a current Swift compiler, Python 3 and a private directory on a local Apple File System (APFS) volume. Reserve at least 128 GiB of free space before downloading. The virtual machine (VM) uses at least four processors, 8 GiB of memory and an 80 GiB sparse disk. A sparse disk occupies space as the guest writes data.

Use only a Mac and guest software you are authorized to use. Check the applicable software terms before installation. Stop other macOS guests first. The lab locks one folder at a time and cannot see guests managed by other products. It creates no login items or user accounts.

## Build and test the helper

From the repository root, run these commands without administrator privileges.

```sh
sh macos/build.sh
python3 macos/test-lab.py
```

The build uses a local signature with the virtualization entitlement. The tests use temporary files to check permissions, locking, interrupted operations, clone errors and cleanup. They do not download macOS or start a VM.

## Install a lab image

Create a new empty folder outside the repository. Use the same directory for all commands.

```sh
lab="$(mktemp -d "$HOME/gitterup-guest.XXXXXXXX")"
printf '%s\n' "$lab"
target/guest-lab probe "$lab"
target/guest-lab download "$lab"
target/guest-lab install "$lab"
```

The probe asks Apple for the latest supported build. Download saves a large Apple restore image as `restore.ipsw`. If you already have a compatible Apple restore image, place a regular copy at that path and skip the download. The installer loads it through [Apple’s Virtualization framework](https://developer.apple.com/documentation/virtualization/installing-macos-on-a-virtual-machine), writes to a new `installing` folder, then moves the completed image into `base`. The original disk and boot files become read-only. The installer refuses to replace an existing base.

## Run a trial

```sh
target/guest-lab trial "$lab"
```

The helper creates a unique folder and clones the disk, boot data and configuration. APFS shares unchanged blocks while keeping writes separate. Each trial creates a fresh virtual machine identity. The guest has no network adapter, shared folders or clipboard connection. The helper checks that the VM remains running for 45 seconds, stops it and removes the copy. For an automated repeat test, run `python3 macos/verify-trial.py "$lab"` after installation. It starts two successive guests, checks for separate file identities, rejects concurrent starts and compares the original file sizes, modification times and permissions after each run. The test compares metadata only. A running VM alone cannot prove that the operating system finished startup, that a user logged in or that a project compiled.

If the process is interrupted, the next operation refuses to reuse an unfinished installation or trial. Confirm the guest has stopped, inspect the reported lab directory and preserve unfinished data outside the lab before retrying. Keep the restore image and guest files private. Do not publish them or put them under version control.

## Remaining work

A usable Mac worker needs a dedicated non-administrator account in the guest, reviewed build tools, an isolated communication path, capacity checks across the host, and verified recovery after interruption. Keep signing credentials and personal accounts off these guests.
