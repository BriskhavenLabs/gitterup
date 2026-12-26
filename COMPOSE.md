# Run the manager in Docker Compose

Use this developer option to keep one manager running on one host. The dashboard and job history live there. A paired Apple Silicon Mac or [Ubuntu worker](LINUX.md) runs checks inside disposable virtual machines. The worker can be on the same Mac if it uses its own data directory. The container has no access to the host’s Docker socket.

## Include both Ubuntu worker types

If the computers you want to add use different processors, run this in the same terminal before building either stack.

```sh
export GITTERUP_UBUNTU=universal
```

The dashboard will offer a single installer that detects the worker processor. Building it requires Docker support for both Linux ARM64 and x64. The first build can take longer. Keep this setting when rebuilding. If Docker cannot build for both processors, run `unset GITTERUP_UBUNTU` and rebuild to get the default installer for the manager’s processor. The setting changes the installer included with the manager. Existing pairings and project permissions stay the same.

## Connect with a GitHub App

Choose one manager per installation. If you already run the Mac manager, you can keep using it. These instructions create a separate installation. Use a trusted private test project with the [machine check](README.md#try-the-check). For a worker on another computer, set the [worker address](#connect-a-worker) first.

From the repository root on a Mac or Linux computer with Docker Compose, run **one** of the following.

- Personal account — `sh compose-app.sh`
- Organization — `sh compose-app.sh example` with your organization name in place of `example`

Open the private link printed in your terminal on this computer within ten minutes. Create the private app, install it only on trusted projects, then return and choose **Find my projects**. Review the selection and choose **Connect**. Return to the terminal for the dashboard link. Automatic checks start off. Anyone with the dashboard link can control the installation. Keep both links private.

If organization approval is pending, share only the suggested message with an owner. Choose **Check again** after approval. If the page expires, rerun the same setup command with the original Compose project and volumes to reuse the registration.

The temporary setup container uses local port 5785. It writes the GitHub App signing key into a separate Docker volume named `keys`. The manager mounts this volume read-only and requests short-lived credentials for individual projects. The files are unencrypted inside Docker. Protect the host, Docker access and backups. No personal token or Mac Keychain is required.

For all subsequent commands in this guide, select the App stack in each new shell.

```sh
export COMPOSE_FILE=compose.app.yaml
docker compose exec -T manager cat /data/dashboard.url
```

For an existing account, open **Manage projects** → **Find projects**. Select a trusted private project and choose **Connect project**. The dashboard verifies access and the machine check. Allow a paired computer separately before running anything. This works while the manager stays online.

To add another organization while builds continue, choose **Add organization**, enter the name and choose **Show setup command**. Run the command in the same folder and Compose project as the running manager. For example, use `sh compose-app.sh example`. The setup service accepts only a new organization. Existing selections, workers and active jobs stay in place. Finish setup within ten minutes. Other GitHub connection changes must wait until setup finishes. A new project starts without an assigned worker.

If the selection was saved but the dashboard did not update, run `docker compose exec -T manager gitterup --data /data repos load-organization example` with the same organization name. This reads saved selections without registering an app again. Older installations need an upgrade before they can add organizations while running.

To replace the selection for an existing account, turn off automatic checks, wait for cleanup, run `docker compose stop manager` and repeat the setup command with the account you want to change. Review all projects you want to keep for that account. If you cancel, run `docker compose start manager` to resume an existing installation. A first installation needs a completed selection.

## Use an existing developer token

This alternative uses `compose.yaml`. Start in a fresh shell without `COMPOSE_FILE`.

1. Choose a trusted private project with the [check workflow and permissions](README.md#try-the-check). Stop any other manager watching that project before enabling automatic checks.
2. Save the project credential described under [developer credentials](README.md#use-an-existing-developer-credential) in a private file outside the checkout. The file must contain only the token. Restrict access to its directory and file. On Linux, the container user (numeric ID 10001) must be able to read the mounted file.
3. From the repository root, replace the sample values below. These commands build a local image and create a persistent volume. Keep the variables set for subsequent Compose commands.

```sh
export GITTERUP_PROJECT=example/my-private-check
export GITTERUP_TOKEN_FILE="$HOME/.config/gitterup/github-token"
docker compose up -d --build
docker compose exec -T manager cat /data/dashboard.url
```

The last command displays a private sign-in link. Open it on the manager host. Anyone who can use that link can control the manager. Read it again after each restart. The dashboard is published on loopback port 5783. Keep the stack on its own Docker network.

## Connect a worker

By default, the worker ports accept connections from the same host. For a different computer, set `GITTERUP_WORKER_IP` to a stable private network address of the **manager host** before starting Compose. Allow each worker to reach only the TCP port shown with its code. Compose reserves 5784 for the first worker and 5786 through 5788 for three more. Keep the address unchanged while paired. Never publish these ports on the internet.

Choose **Add computer**. For Linux, expand **Set up an Ubuntu worker**. Download the [installer](LINUX.md#get-the-installer-from-docker-compose). If the button names a processor, check that it matches the worker. Copy it to the worker and complete preparation first. The download contains no manager configuration or credentials.

Choose **Create code**. On Linux, enter the address and code in the installer. In the Mac app, choose **Join an existing installation**, verify the computer and select **Enter the manager address**. Enter the address and code shown on the dashboard. Confirm the computer name on the manager, then start the worker. Check the project name and choose **Allow for this project**. You can change permissions under **Manage projects**. Choose **Git it up!** when connected. Compose uses manual addressing because discovery broadcasts stay inside the container network.

To add a second computer, choose **Manage computer** → **Add another computer**. Enter the new address and code on that computer. Each project uses one worker. Choose **Paired computer** and **Switch this project** to move it. Removing a worker leaves its projects without a worker until you choose one. Offline computers keep their places.

Upgrading an existing installation? Update the Compose file and manager image together. Recreate the manager with `docker compose up -d --build` using your original Compose project and volume. Existing workers keep port 5784.

## Stop or update

Let checks finish first. Use `docker compose down` to stop the stack. Keep the named volume containing pairing keys, settings and job history private. Removing it loses the pairing and history. Use the same Compose project and variables when starting again. To rotate a developer token, replace the file and run `docker compose up -d --force-recreate`.

## Back up and restore a GitHub App installation

Keep automatic checks off and wait for cleanup. Use a private encrypted backup location outside your checkout. The archive includes both the GitHub signing keys and worker pairing data. Keep the original source revision and worker address. Run these commands with `COMPOSE_FILE=compose.app.yaml` exported.

```sh
umask 077
backup_dir=$(mktemp -d "$HOME/gitterup-backup.XXXXXXXX") &&
docker compose stop manager &&
docker compose run --rm -T --no-deps --entrypoint tar manager \
  -C / --exclude=data/dashboard.url --exclude=data/manager.lock -cf - data keys > "$backup_dir/app.tar" &&
tar -tf "$backup_dir/app.tar" >/dev/null
```

Resume with `docker compose start manager` after backup. For a restore, leave the original manager stopped. Use only a trusted archive. Restore to a new Compose project with empty volumes and the same source revision. Set `backup_dir` to the saved folder when using another shell.

```sh
export COMPOSE_PROJECT_NAME=gitterup-app-restored
docker compose build manager &&
docker compose run --rm -T --no-deps --entrypoint sh setup \
  -ec 'cd / && test -z "$(ls -A /data)" && test -z "$(ls -A /keys)" && tar -xf -' < "$backup_dir/app.tar" &&
docker compose up -d --no-build manager &&
docker compose exec -T manager cat /data/dashboard.url
```

Check the selected projects, history and paired computer. Keep using the new project name. To roll back before accepting work, stop the restored stack and start the original one. Never run two copies with the same credentials.

## Back up and restore a developer token installation

Turn off automatic checks and wait until every job shows verified cleanup. Keep the credential file, project list, worker address and source revision separately. On a Mac or Linux host, use a private encrypted location outside the checkout. This archive includes the pairing key and job history. Anyone with the archive could impersonate the manager.

```sh
umask 077
backup_dir=$(mktemp -d "$HOME/gitterup-backup.XXXXXXXX") &&
docker compose stop manager &&
docker compose run --rm -T --no-deps --entrypoint tar manager \
  -C /data --exclude=dashboard.url --exclude=manager.lock -cf - . > "$backup_dir/state.tar" &&
tar -tf "$backup_dir/state.tar" >/dev/null
```

If a command fails, keep the original volume. Run `docker compose start manager` to resume the original installation when finished backing up.

For a restore, keep the original manager stopped. Use only an archive you trust. Start from the same source revision and settings. Choose a new Compose project name to leave the original volume intact. Set `backup_dir` to the directory above if using another shell.

```sh
export COMPOSE_PROJECT_NAME=gitterup-restored
docker compose build manager &&
docker compose run --rm -T --no-deps --entrypoint sh manager \
  -ec 'cd /data && test -z "$(ls -A)" && tar -xf -' < "$backup_dir/state.tar" &&
docker compose up -d --no-build &&
docker compose exec -T manager cat /data/dashboard.url
```

Verify the expected job history and worker connection before resuming checks. Keep using the restored project name for subsequent commands. To roll back before accepting new work, stop the restored stack, return to the original Compose project name and start its manager. Never run two managers with the same pairing key.

## Verify guided setup without GitHub

Run `docker compose -f compose.app.yaml build manager`, then `node tests/compose-app.mjs` with Node.js 26, OpenSSL 3 and Docker Compose installed. The test uses an internal network, a temporary certificate and a simulated GitHub service. It checks registration, explicit project selection, denied access, signing after restart and restoration into new volumes. It never opens a browser or uses a real account.

## Verify a disposable token installation

With the [development build](README.md#build-from-source) and browser test dependencies installed, set `COMPOSE_PROJECT_NAME=gu-trial-local` in the environment before starting an empty stack on the default ports. For an offline check, use a file containing the word `offline` and a fictional project. Run `(cd ui && node check-compose.mjs)`. It pairs four temporary worker processes, verifies that only the approved one can run checks, tests reconnecting after restart and reuses a port after removal. Add `--live` only with a prepared worker, a real credential and an authorized private test project. This dispatches a machine check and verifies the saved result after restart.

For the universal installer trial, export `GITTERUP_UBUNTU=universal` before building and keep it set while testing. The test uses Python 3 to inspect the downloaded archive and runs each executable in a disposable Ubuntu container. This verifies selection without installing services or starting a virtual machine.

Add `--restore` to exercise backup and recovery on a new temporary volume. This stops the trial manager, restores its data into a second stack, verifies history and reconnection, then deletes the second stack. The original trial stays stopped and retains its pairings. Discard its volume only after confirming the trial is complete and no jobs need cleanup.

## Check recovery with a worker on another Mac

Use a disposable manager, a separate prepared worker and an authorized test project with the [project workflow](.github/workflows/gitterup-project.yml). Keep automatic checks off. This test deliberately interrupts one build. Never use a manager that serves other work for this test.

1. Set the private worker address as described above and pair the second Mac. Select **Project code**, then **Test project**.
2. Wait for **Running your check**. Open the run from its history entry and record its number. On the manager host, run `docker compose stop -t 0 manager`. This stops the manager immediately.
3. Leave the manager stopped. On the worker, run `limactl list` and confirm the new temporary machine disappears. The prepared template should remain.
4. Run `docker compose start manager`. Get the new private link with `docker compose exec -T manager cat /data/dashboard.url`. Expect the same run in history. While GitHub releases the runner, **Waiting for GitHub** can remain visible for several minutes. The worker stays reserved.
5. Confirm cleanup shows **Verified**, the project has no leftover runner from this run and no duplicate build started. Select **Machine check**, then **Git it up!** to verify the same worker can complete a fresh check.
