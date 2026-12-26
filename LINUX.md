# Add an Ubuntu worker

Use a spare Ubuntu 24.04 computer to run checks. Keep the dashboard and GitHub login on your [Mac](README.md#first-mac) or [Docker manager](COMPOSE.md). Only run projects you trust.

ARM64 has run real jobs. **x64 is experimental.** The package has been tested under emulation. A full build with hardware virtualization on an x64 computer still needs verification.

Both types use the same project files. Upgrade the manager first. If it reports a changed check, review the differences in GitHub before updating each file. The new files let either processor accept the job and check that the runner matches the guest before running code.

## Prepare the computer

Use a regular account with four or more processor cores, at least 8 GiB of usable memory and 24 GiB of free space in your home folder. Enable hardware virtualization. Ubuntu must provide access to the kernel virtual machine device (`/dev/kvm`). A cloud server or virtual machine may lack this feature.

### Get the installer from a Mac

In GitterUp, choose **GitterUp → Show Ubuntu Installer in Finder**. Finder selects a copy you can transfer. GitterUp can recreate this copy if you move it. This menu item appears in [Mac builds with the Ubuntu installer](README.md#build-the-disk-image).

Copy the archive to your Ubuntu computer and extract it in an empty folder. The installer picks the correct program for that computer. The same download works for both processor types. Continue at [Install on Ubuntu](#install-on-ubuntu). The archive contains no login or pairing information.

### Get the installer from Docker Compose

Choose **Add computer** or **Manage computer** → **Set up an Ubuntu worker**. If you see **Download Ubuntu installer** with no processor name, use it on either supported processor. The [universal Compose build](COMPOSE.md#include-both-ubuntu-worker-types) picks the program automatically.

If the button names a processor, run `uname -m` on the worker. Choose the download only if the processor matches. ARM64 appears as `aarch64` and x64 appears as `x86_64`.

Copy the archive to the worker and extract it in an empty folder. It includes the worker software, setup script and service file. Keep your private dashboard link on the manager. You can reuse the archive for more workers of the same type. Continue at [Install on Ubuntu](#install-on-ubuntu).

### Build the installer yourself

If your manager does not offer the installer you need, use Docker from the repository root. To make one archive for both processors, run `bash linux/package-universal.sh gitterup-ubuntu.tar.gz`. Docker must be able to build both ARM64 and x64 images. To verify the package using Python 3 and two disposable Ubuntu containers, run `bash tests/ubuntu-installer.sh gitterup-ubuntu.tar.gz`. This checks processor selection before account changes. It does not test hardware virtualization.

To build for just the current processor, run the command below. Copy the whole folder to the worker, preserving executable permissions.

```sh
docker build --target linux-worker --output type=local,dest=gitterup-worker .
```

To build for another processor, add `--platform linux/amd64` for x64 or `--platform linux/arm64` for ARM64 after `docker build`. Use a separate output folder for each. The installer checks the processor before changing your account.

## Install on Ubuntu

On the worker, sign in and run the installer from that folder.

```sh
cd gitterup-worker
./install-worker.sh
```

Setup asks before installing Ubuntu packages, granting your account access to virtualization or downloading Lima, which manages the disposable machines. The worker runs without a desktop. Setup skips optional graphics packages.

If setup says **Access is pending**, sign out of all sessions on that computer and sign back in, or restart Ubuntu. Run `./install-worker.sh` again in the same folder. Setup remembers the permission grant. If the background service still lacks access, restart Ubuntu to refresh its permissions.

The first run downloads Ubuntu and build tools, then starts and removes a test machine. This can take several minutes. Wait for **Build computer verified** before creating the pairing code. If preparation fails, the installer shows the last few diagnostic lines. Fix the problem and rerun the installer.

## Connect once

1. On the manager choose **Add computer** and **Create code**.
2. In the installer, name the worker. Enter the address shown with the code, including its port. For a Mac manager you can leave this blank to search the local network. For Docker, follow the [private network instructions](COMPOSE.md#connect-a-worker).
3. Enter the eight digits privately. Confirm the matching computer name on the manager. Check the manager name in the installer before agreeing to start at login.
4. On the dashboard, check the project name under **Manage computer** and choose **Allow for this project**. To change access later, open **Manage projects**.
5. On a dedicated computer, you can allow Ubuntu to start the worker at boot and keep it online after you sign out. This changes **all user services in your account**. Choose **N** to keep your current settings. To decide later, run `./install-worker.sh` again in a terminal with the worker running.
6. Select the worker if prompted, choose **Machine check** and press **Git it up!**. Open the result and verify cleanup.

## Stop or reconnect

The worker runs as a user service. Without startup at boot, it can stop after your last session ends. Check the account setting with `loginctl show-user "$USER" -p Linger`. If it says `yes`, Ubuntu keeps the account’s services running after sign-out. Stopping or disconnecting GitterUp leaves this setting in place. If you enabled it here and no other services need it, undo it with `sudo loginctl disable-linger "$USER"`.

Check the service with `systemctl --user status gitterup-worker.service`. If setup stopped after pairing, rerun the same installer to finish. To stop, pause work and wait for cleanup, then run `systemctl --user disable --now gitterup-worker.service`. Restart with `systemctl --user enable --now gitterup-worker.service`.

## Update or roll back a paired worker

Keep the previous bundle. Build or obtain a trusted replacement bundle for the same processor and copy it into a new folder. The installer runs the supplied executable as your account. Its version check cannot prove who built it.

1. On the manager, pause the computer and wait for cleanup. From the terminal use `gitterup machines list` and then `gitterup machines drain ID` with the paired computer’s full ID. Leave the worker service running.
2. On Ubuntu, enter the new bundle folder and run `./install-worker.sh --update`. Confirm the restart. The installer checks the service, locks out new assignments, saves the current executable, and switches versions. It leaves the pairing, service settings and base image alone.
3. Check the manager for reconnection. The local start check verifies that the worker process loaded its pairing. It cannot confirm a network connection. When connected, resume the computer and run a machine check. Resuming lets any waiting work start.

If startup fails the installer tries to restore the previous worker automatically. If the service starts but cannot reconnect, leave it paused and run `./install-worker.sh --rollback` in the new bundle folder. After a successful switch the previous version becomes the next rollback target. Check the connection before resuming.

A custom service, active assignment, incomplete cleanup or another update prevents switching. Resolve the condition before retrying. If recovery itself fails, leave the computer paused and inspect the service log and the saved copy in the dated private folder shown by the installer. Keep the backups under `~/.local/share/gitterup` private.

## Move to another manager

Wait for cleanup. On the old manager choose **Manage computer**, **Remove computer** and **Confirm removal** to revoke access. On the worker run this from the same installer folder.

```sh
./install-worker.sh --disconnect
```

This disables the login service and moves the private pairing to a dated backup in `~/.local/share/gitterup`. Keep that folder private. Disconnecting locally cannot revoke access on the old manager. The installer keeps the executable, service file and stopped base machine so you can run `./install-worker.sh` again and pair with a new code.
