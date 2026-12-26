# Add an Ubuntu worker

Use a spare Ubuntu 24.04 computer to run checks. Keep the dashboard and GitHub login on your [Mac](README.md#first-mac) or [Docker manager](COMPOSE.md). Only run projects you trust.

ARM64 has run real jobs. **x64 is experimental.** The package has been tested under emulation. A full build with hardware virtualization on an x64 computer still needs verification.

Both types use the same project files. Upgrade the manager first. If it reports a changed check, review the differences in GitHub before updating each file. The new files let either processor accept the job and check that the runner matches the guest before running code.

## Prepare the computer

Use a regular account with four or more processor cores, at least 8 GiB of usable memory and 24 GiB of free space in your home folder. Enable hardware virtualization. Ubuntu must provide access to the kernel virtual machine device (`/dev/kvm`). A cloud server or virtual machine may lack this feature.

This developer preview has no published installer. From the repository root on a computer with Docker and the same processor type as the worker, build the folder below. Copy the whole folder to the worker, preserving executable permissions.

```sh
docker build --target linux-worker --output type=local,dest=worker-bundle .
```

To build for another processor, add `--platform linux/amd64` for x64 or `--platform linux/arm64` for ARM64 after `docker build`. Use a separate output folder for each. The installer checks the processor before changing your account.

On the worker, sign in and run the installer from that folder.

```sh
cd worker-bundle
./install-worker.sh
```

Setup asks before installing Ubuntu packages, granting your account access to virtualization or downloading Lima, which manages the disposable machines. If asked to sign out, sign back in and run the same command again. The first run downloads Ubuntu and build tools, then starts and removes a test machine. Wait for the pairing prompt before creating a code.

## Connect once

1. On the manager choose **Add computer** and **Create code**.
2. In the installer, name the worker. Enter the address shown with the code, including its port. For a Mac manager you can leave this blank to search the local network. For Docker, follow the [private network instructions](COMPOSE.md#connect-a-worker).
3. Enter the eight digits privately. Confirm the matching computer name on the manager. Check the manager name in the installer before agreeing to start at login.
4. On the dashboard, check the project name under **Manage computer** and choose **Allow for this project**. To change access later, open **Manage projects**.
5. Select the worker if prompted, choose **Machine check** and press **Git it up!**. Open the result and verify cleanup.

## Stop or reconnect

The worker runs as a user service. It can stop after your last session ends. On a dedicated machine, an administrator can use `sudo loginctl enable-linger "$USER"` to keep **all** your user services running between logins and start them at boot. Reverse that change with `sudo loginctl disable-linger "$USER"` if you enabled it here.

Check the service with `systemctl --user status gitterup-worker.service`. If setup stopped after pairing, rerun the same installer to finish. To stop, pause work and wait for cleanup, then run `systemctl --user disable --now gitterup-worker.service`. Restart with `systemctl --user enable --now gitterup-worker.service`.

## Move to another manager

Wait for cleanup. On the old manager choose **Manage computer**, **Remove computer** and **Confirm removal** to revoke access. On the worker run this from the same installer folder.

```sh
./install-worker.sh --disconnect
```

This disables the login service and moves the private pairing to a dated backup in `~/.local/share/gitterup`. Keep that folder private. Disconnecting locally cannot revoke access on the old manager. The installer keeps the executable, service file and stopped base machine so you can run `./install-worker.sh` again and pair with a new code.
