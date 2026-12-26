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

On the worker, sign in and extract the archive in your home folder. Keep it there until setup finishes. Ubuntu can clear temporary folders such as `/tmp` during a restart. Open a terminal in the folder containing `gitterup-worker`. To check the computer before installing anything, run these commands.

```sh
cd gitterup-worker
./install-worker.sh --check
```

This shows the available processor cores, usable memory and build drive space. It checks for virtualization and a user service manager and lists any tools or permissions setup will ask for. It makes no changes, starts no guest and needs no pairing code. A failed check exits with code 1. Fix the reported problem and repeat the check. A passing result means you can proceed to installation. Setup tests the actual build environment later.

To install, run this command from the same folder.

```sh
./install-worker.sh
```

Setup asks before installing Ubuntu packages, granting your account access to virtualization or downloading Lima, which manages the disposable machines. The worker runs without a desktop. Setup skips optional graphics packages.

If setup says **Access is pending**, sign out of all sessions on that computer and sign back in, or restart Ubuntu. Run `./install-worker.sh` again in the same folder. Setup remembers the permission grant. If the background service still lacks access, restart Ubuntu to refresh its permissions.

The first run downloads Ubuntu and build tools. A temporary machine compiles and runs a sample program as the build user and checks the runner version before cleanup. This can take several minutes. Wait for **Build computer verified** before creating the pairing code. If preparation fails, the installer shows the last few diagnostic lines. Fix the problem and rerun the installer.

## Connect once

1. On the manager choose **Add computer** and **Create code**.
2. In the installer, name the worker. Enter the address shown with the code, including its port. For a Mac manager you can leave this blank to search the local network. For Docker, follow the [private network instructions](COMPOSE.md#connect-a-worker).
3. Enter the eight digits privately. Confirm the matching computer name on the manager. Check the manager name in the installer before agreeing to start at login.
4. On the dashboard, check the project name under **Manage computer** and choose **Allow for this project**. To change access later, open **Manage projects**.
5. On a dedicated computer, you can allow Ubuntu to start the worker at boot and keep it online after you sign out. This changes **all user services in your account**. Choose **N** to keep your current settings. To decide later, run `./install-worker.sh` again in a terminal with the worker running.
6. Select the worker if prompted, choose **Machine check** and press **Git it up!**. Open the result and verify cleanup.

## Check the connection

After startup, setup waits up to ten seconds for the worker to answer the paired manager. To check again from the installer folder without changing anything, run

```sh
./install-worker.sh --status
```

- **Connected to the GitterUp manager** means the worker has answered a message from its paired manager and the session is still open. It can take up to 25 seconds to detect a silent network failure while idle. Allow more time during machine preparation or cleanup. Check the dashboard for project permission and availability.
- **Worker running. Connection not confirmed.** Check that the manager is running and both computers can reach each other. The worker keeps trying. Older workers lack this signal, so check the dashboard after a rollback.
- **Worker service is stopped or still starting** means the installed service has yet to report that it loaded the pairing. Wait a few seconds and check again. If it stays stopped, see the restart instructions below.
- **This computer is not paired** means you need to complete setup before the worker can connect.

The command exits with 0 for a confirmed connection, 2 for an unconfirmed connection or missing pairing, and 1 for a setup error. It needs no GitHub credentials. A failed connection check does not undo an otherwise successful installation.

## Stop or reconnect

The worker runs as a user service. Without startup at boot, it can stop after your last session ends. Check the account setting with `loginctl show-user "$USER" -p Linger`. If it says `yes`, Ubuntu keeps the account’s services running after sign-out. Stopping or disconnecting GitterUp leaves this setting in place. If you enabled it here and no other services need it, undo it with `sudo loginctl disable-linger "$USER"`.

Check the service with `systemctl --user status gitterup-worker.service`. If setup stopped after pairing, rerun the same installer to finish. To stop, pause work and wait for cleanup, then run `systemctl --user disable --now gitterup-worker.service`. Restart with `systemctl --user enable --now gitterup-worker.service`.

## Update or roll back a paired worker

Keep the previous bundle. Build or obtain a trusted replacement bundle for the same processor and copy it into a new folder. The installer runs the supplied executable as your account. Its version check cannot prove who built it.

1. On the manager, pause the computer and wait for cleanup. From the terminal use `gitterup machines list` and then `gitterup machines drain ID` with the paired computer’s full ID. Leave the worker service running.
2. On Ubuntu, enter the new bundle folder and run `./install-worker.sh --update`. Confirm the restart. The installer checks the service, locks out new assignments, saves the current executable, and switches versions. It leaves the pairing, service settings and base image alone.
3. Check the manager for reconnection. Setup checks that the new service loaded its pairing, then reports whether it has answered the manager. If the connection is unconfirmed, keep the worker paused and run `./install-worker.sh --status` again. When connected, resume the computer and run a machine check. Resuming lets any waiting work start.

If startup fails the installer tries to restore the previous worker automatically. If the service starts but cannot reconnect, leave it paused and run `./install-worker.sh --rollback` in the new bundle folder. After a successful switch the previous version becomes the next rollback target. Check the connection before resuming.

A custom service, active assignment, incomplete cleanup or another update prevents switching. Resolve the condition before retrying. If recovery itself fails, leave the computer paused and inspect the service log and the saved copy in the dated private folder shown by the installer. Keep the backups under `~/.local/share/gitterup` private.

## Move to another manager

Wait for cleanup. On the old manager choose **Manage computer**, **Remove computer** and **Confirm removal** to revoke access. On the worker run this from the same installer folder.

```sh
./install-worker.sh --disconnect
```

This disables the login service and moves the private pairing to a dated backup in `~/.local/share/gitterup`. Keep that folder private. Disconnecting locally cannot revoke access on the old manager. The installer keeps the executable, service file and stopped base machine so you can run `./install-worker.sh` again and pair with a new code.

If you downloaded a newer installer after disconnecting, run it without arguments. Confirm replacement when asked. It saves the previous program in a private dated folder before switching. A connected worker still needs `--update`. If several managers answer, use the address next to the code, including its port.

## Test readiness in a disposable account

Use a fresh Ubuntu 24.04 account with virtualization available, at least four usable cores including CPUs 0 and 1, and no previous Lima or worker installation. From the extracted installer directory run `bash /path/to/tests/ubuntu-readiness.sh` using the test from the source tree. It limits the installer to two cores to verify early refusal, then checks all cores and declines setup. It fails if worker files appear.

## Test connection reporting in a disposable account

Use an Ubuntu 24.04 test account with a running systemd user session, Python 3 and no existing GitterUp worker service. Extract the universal installer. From inside its `gitterup-worker` folder, run `bash /path/to/repository/tests/ubuntu-connection.sh` with the actual path to the test script.

The test starts a temporary worker service and a local manager with a dummy credential. It verifies the installer’s messages and exit codes before pairing, while stopped, when disconnected and after restarting each process. It removes the temporary files and service on exit. It never starts a build or changes startup at login.
