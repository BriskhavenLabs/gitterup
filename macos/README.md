# Disposable macOS guest lab

This experiment checks whether an Apple Silicon Mac can install macOS on a virtual disk, start a disposable copy and remove it. It runs independently of the manager. Keep native Mac jobs on their existing computers. The lab has no GitHub connection or runner.

## Before starting

Use a dedicated Apple Silicon test Mac with macOS 14 or later, a current Swift compiler, Python 3 and a private directory on a local Apple File System (APFS) volume. Reserve at least 128 GiB of free space before downloading. The virtual machine (VM) uses at least four processors, 8 GiB of memory and an 80 GiB sparse disk. A sparse disk occupies space as the guest writes data.

Use only a Mac and guest software you are authorized to use. Check the applicable software terms before installation. Stop other macOS guests first. The lab locks one folder at a time and cannot see guests managed by other products. It creates no login items or user accounts automatically.

## Build and test the helper

From the repository root, run these commands without administrator privileges.

```sh
sh macos/build.sh
sh macos/test-media.sh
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

## Open macOS setup when you are at the Mac

Use a separate persistent guest for first-time setup. This keeps the installed base read-only. The first command creates a private copy and saves its virtual machine identity. Repeating it preserves the copy. The second opens a native window and resumes that same offline guest.

```sh
target/guest-lab prepare "$lab"
target/guest-lab setup "$lab"
```

Review any terms yourself. Keep the guest offline, skip personal sign-in and use unique local credentials reserved for this lab. If setup requires a local administrator, keep it separate from the **Standard** account intended for builds. Never add signing keys, real project secrets or personal data. A future disposable clone can see everything stored in this guest.

Use **Shut Down** inside the guest’s Apple menu to close the setup window. If macOS stops responding, closing the window offers **Force stop**. This can lose unsaved changes. Open setup again and shut down normally before attempting a trial.

After a normal guest shutdown, run `target/guest-lab trial-prepared "$lab"` to start a disposable copy with a new identity. The shutdown record indicates only that the guest reported a stop. It does not confirm account setup, build readiness or a trustworthy disk. The regular `trial` command continues to use the clean base. Setup files live separately from disposable trials and recovery never removes them. If preparation fails, inspect the private `preparing` folder and preserve incomplete files outside the lab before retrying.

The optional `python3 macos/verify-setup.py "$lab"` test creates an isolated scratch directory, simulates a shutdown record for a fresh, unused copy and runs a disposable trial. It starts the real setup helper twice with its window hidden, checks forced stops and verifies the saved identity. Interactive setup and a guest-initiated shutdown still need hands-on testing.

## Verify a standard account offline

This optional lab check tests a small temporary workspace before any project runs. It needs a person at the Mac. Create a local administrator and a separate **Standard** user inside the setup guest. Use new local accounts with no personal data. No GitHub login is required.

1. Review `macos/guest/Install.command`, `macos/guest/probe.c` and `macos/guest/build.c` before building the helper. Keep `target/guest-tools.iso` beside the executable. The local signature checks file integrity only.
2. Use `target/guest-lab setup-tools "$lab"` in place of `setup` to attach the read-only **GitterUpLab** disk. The disk contains only the installer and probe. No host folder is shared.
3. Inside the guest, open **Install.command** from that disk as the guest administrator. Enter the standard account’s short name. Confirm only inside the guest. The installer adds a startup check under that account in the setup copy. It refuses to replace an existing installation. If the guest blocks installation, stop and review the problem.
4. Shut down from the guest’s Apple menu. On the host run `target/guest-lab verify "$lab"`. This starts a fresh copy with a private virtual socket and no network or setup disk. Allow two minutes for the reply.
5. A successful reply means the guest reports that its startup account is a non-administrator and it created, wrote, read and removed a temporary workspace. If the account check fails, review the standard account in the setup copy. If there is no reply, check installation and startup there before retrying. The host stops and removes the disposable copy even on a timeout. Follow the recovery instructions below for an interrupted cleanup.

The startup program sends a fixed four-byte status and accepts no instructions. The host rejects extra bytes, early disconnects and unknown statuses. This is a guest self-report. It cannot authorize project execution or establish image integrity. Actual account setup and a successful reply from an installed guest require separate verification.

## Bring a compiler into an offline guest

Use a Command Line Tools disk image from Apple that you have checked and are authorized to install in the guest. Choose a version compatible with the guest. Keep it outside the repository in a private local folder. The helper accepts a regular `.dmg` you own, smaller than 4 GiB, without links or write permission for other users. Checking the disk format cannot verify the publisher. The helper copies the file contents only. Host metadata such as quarantine attributes is excluded. Never use an image from an unknown source.

After `prepare`, use this command instead of `setup-tools`. Replace the example path with your installer. The command opens the setup guest and temporarily needs space for two additional copies of the image.

```sh
target/guest-lab setup-compiler "$lab" "/path/to/Command Line Tools.dmg"
```

1. Inside the guest, open **DeveloperTools**, then **Command Line Tools.dmg**. The host does not open the installer or share the containing folder.
2. Review the installer and its publisher inside the guest. Stop if you cannot confirm its origin. Complete installation and review any terms yourself.
3. Install the probe from the separate **GitterUpLab** disk as described above if needed. Shut down from the guest’s Apple menu.

Both setup volumes are read-only. Neither is attached during a build check. The temporary installer volume is removed when setup exits. After an interruption, inspect any `compiler-` folder in the private lab directory. Preserve it outside the lab after confirming no guest uses it. The next compiler setup refuses to overwrite or delete it.

## Verify a native sample build

When Apple Command Line Tools are installed in the setup guest, the current startup check also compiles a fixed C program and verifies that it exits with the expected value. This runs at startup even when you request only workspace verification. The compiler and software development kit must be under `/Library/Developer/CommandLineTools` in the guest. The lab does not install them, enable networking or transfer host tools into the guest.

After a clean guest shutdown, run `target/guest-lab verify-build "$lab"` twice. Each attempt must report a successful build and removal of the disposable copy. The host rejects an older workspace-only reply, missing tools, compilation or execution failure, and any response with extra bytes. A timeout also fails. Check the guest setup before retrying. This fixed program uses no repository code, credentials or input supplied over the socket.

To check just the compiler path on a lab Mac with Command Line Tools, run these commands from the repository root. The test compiles and runs the sample twice with fresh temporary directories. It also checks a missing executable and an unexpected exit code. It never installs or runs the guest startup service.

```sh
mkdir -p target
xcrun --sdk macosx clang -arch arm64 -mmacosx-version-min=14 -Wall -Wextra -Werror macos/test-build.c -o target/test-build
target/test-build
```

A passing host test leaves guest execution unverified.

The hidden `verify-setup.py` test checks the parser with local socket pairs, boots a real disposable guest with no probe, expects a timeout, checks removal and starts a hidden setup copy with the tools disk attached. It checks a second volume with a harmless sample disk image and compares its contents after shutdown. It uses a shorter timeout and never accepts guest terms.

## Recover an interrupted trial

Run `target/guest-lab recover "$lab"` to clean up without starting a new guest. The next trial also does this automatically. The lab records the private folder and each completed copy in a local file. It checks identities, ownership, permissions and open file references before removing the recorded files. If shutdown is still in progress, wait and retry.

An unfinished installation, missing or corrupt record, unexpected file or changed identity requires inspection. A crash between creating a copy and recording it can leave an unrecognized file. Confirm the guest has stopped and preserve uncertain data outside the lab. Keep all restore images, records and guest files private and outside version control.

Run `python3 macos/verify-recovery.py "$lab"` in a clean lab to interrupt one disposable guest on purpose. This test terminates only its own helper. It confirms that unknown, busy, linked and replaced files prevent cleanup, restores the test files and starts a fresh guest. A final recovery should find nothing left to remove.

## Remaining work

A usable Mac worker needs a dedicated non-administrator account in the guest, reviewed build tools, an isolated communication path, capacity checks across the host, and verified recovery after interruption. Keep signing credentials and personal accounts off these guests.
