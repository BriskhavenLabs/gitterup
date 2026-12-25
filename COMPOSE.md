# Run the manager in Docker Compose

Use this developer option to keep one manager running on one host. The dashboard and job history live there. A paired Apple Silicon Mac or [Ubuntu ARM64 worker](LINUX.md) runs checks inside disposable virtual machines. The worker can be on the same Mac if it uses its own data directory. The container has no access to the host’s Docker socket.

## Start the manager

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

By default, the worker port accepts connections from the same host. For a different computer, set `GITTERUP_WORKER_IP` to a stable private network address of the **manager host** before starting Compose. Allow only the worker Mac to reach TCP port 5784. Keep that address unchanged while paired. Never publish either port on the internet.

Choose **Add computer**, then **Create code**. On Linux, enter the address and code in the [worker installer](LINUX.md). In the Mac app, choose **Join an existing installation**, verify the computer and select **Enter the manager address**. Enter the address and code shown on the dashboard. Confirm the computer name on the manager, then start the worker. Choose **Git it up!** when connected. Compose uses manual addressing because discovery broadcasts stay inside the container network.

The manager accepts one paired worker. To run a native manager with the same restriction, use `gitterup serve --manager-only` with a fresh data directory.

## Stop or update

Let checks finish first. Use `docker compose down` to stop the stack. Keep the named volume containing pairing keys, settings and job history private. Removing it loses the pairing and history. Use the same Compose project and variables when starting again. To rotate the credential, replace the file and run `docker compose up -d --force-recreate`.

## Back up and restore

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

## Verify a disposable installation

With the [development build](README.md#build-from-source) and browser test dependencies installed, set `COMPOSE_PROJECT_NAME=gu-trial-local` in the environment before starting an empty stack on the default ports. For an offline check, use a file containing the word `offline` and a fictional project. Run `(cd ui && node check-compose.mjs)`. It pairs a temporary native worker, restarts the manager, verifies reconnection and removes the pairing. Add `--live` only with a prepared worker, a real credential and an authorized private test project. This dispatches a machine check and verifies the saved result after restart.

Add `--restore` to exercise backup and recovery on a new temporary volume. This stops the trial manager, restores its data into a second stack, verifies history and reconnection, then deletes the second stack. The original trial stays stopped and retains its pairing. Discard its volume only after confirming the trial is complete and no jobs need cleanup.

## Check recovery with a worker on another Mac

Use a disposable manager, a separate prepared worker and an authorized test project with the [project workflow](.github/workflows/gitterup-project.yml). Keep automatic checks off. This test deliberately interrupts one build. Never use a manager that serves other work for this test.

1. Set the private worker address as described above and pair the second Mac. Select **Project code**, then **Test project**.
2. Wait for **Running your check**. Open the run from its history entry and record its number. On the manager host, run `docker compose stop -t 0 manager`. This stops the manager immediately.
3. Leave the manager stopped. On the worker, run `limactl list` and confirm the new temporary machine disappears. The prepared template should remain.
4. Run `docker compose start manager`. Get the new private link with `docker compose exec -T manager cat /data/dashboard.url`. Expect the same run in history. While GitHub releases the runner, **Waiting for GitHub** can remain visible for several minutes. The worker stays reserved.
5. Confirm cleanup shows **Verified**, the project has no leftover runner from this run and no duplicate build started. Select **Machine check**, then **Git it up!** to verify the same worker can complete a fresh check.
