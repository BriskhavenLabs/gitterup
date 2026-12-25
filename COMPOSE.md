# Run the manager in Docker Compose

Use this developer option to keep one manager running on one host. The dashboard and job history live there. A paired Apple Silicon Mac runs checks inside disposable virtual machines. The worker can be on the same Mac if it uses its own data directory. The container has no access to the host’s Docker socket.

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

## Connect a Mac

By default, the worker port accepts connections from the same host. For a different Mac, set `GITTERUP_WORKER_IP` to a stable private network address of the **manager host** before starting Compose. Allow only the worker Mac to reach TCP port 5784. Keep that address unchanged while paired. Never publish either port on the internet.

Choose **Add computer**, then **Create code**. In the Mac app, choose **Join an existing installation**, verify the computer and select **Enter the manager address**. Enter the address and code shown on the dashboard. Confirm the computer name on the manager, then start the worker on the Mac. Choose **Git it up!** when connected. Compose uses manual addressing because discovery broadcasts stay inside the container network.

The manager accepts one paired worker. To run a native manager with the same restriction, use `gitterup serve --manager-only` with a fresh data directory.

## Stop or update

Let checks finish first. Use `docker compose down` to stop the stack. Keep the named volume containing pairing keys, settings and job history private. Removing it loses the pairing and history. Use the same Compose project and variables when starting again. To rotate the credential, replace the file and run `docker compose up -d --force-recreate`.

## Verify a disposable installation

With the [development build](README.md#build-from-source) and browser test dependencies installed, set `COMPOSE_PROJECT_NAME=gu-trial-local` in the environment before starting an empty stack on the default ports. For an offline check, use a file containing the word `offline` and a fictional project. Run `(cd ui && node check-compose.mjs)`. It pairs a temporary native worker, restarts the manager, verifies reconnection and removes the pairing. Add `--live` only with a prepared worker, a real credential and an authorized private test project. This dispatches a machine check and verifies the saved result after restart.
