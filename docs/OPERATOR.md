# Operator & Developer Guide

Reference commands for managing a running GitterUp installation, refreshing base images, packaging, and running tests. All examples use fictional repository names such as `acme/web-app`.

---

## Live status, alerts, and reports

These commands talk to the running manager over its local loopback session (`dashboard.url`) and need no GitHub credentials.

```sh
# Short live status for the first connected repository (or one specific repo)
gitterup status --live
gitterup --selected acme/web-app status --live

# List connected repositories and verify GitHub App read access (starts no builds)
gitterup repos list
gitterup repos verify
gitterup --selected acme/web-app repos verify

# Inspect existing workflows and preview runs-on migration / rollback diffs (read-only)
gitterup --selected acme/web-app repos inspect
gitterup --selected acme/web-app repos migrate
gitterup --selected acme/web-app repos migrate --patch forward --revision <full-sha>
gitterup --selected acme/web-app repos migrate --patch rollback --revision <full-sha>

# Check alerts (exit 3 if attention is needed, 0 if clear, 1 on error)
gitterup alerts --check

# Summarize build counts and stage timings across the last 30 days (or --days 0 for all history)
gitterup report --days 30
gitterup --selected acme/web-app report --days 7 --json
```

For a Docker Compose manager, prefix commands with `docker compose exec -T manager gitterup --data /data ...`.

---

## Maintenance: pause, drain, and resume computers

Draining pauses new assignments on a computer across all repositories while allowing active jobs and cleanup to finish.

```sh
# List the local computer and all paired workers with their IDs
gitterup machines list

# Drain and pause a computer (use "local" or a worker UUID)
gitterup machines drain local
gitterup machines drain <worker-id>

# Resume accepting queued jobs after maintenance
gitterup machines resume local
gitterup machines resume <worker-id>
```

---

## Refresh or roll back the Ubuntu build image

Each build clones a prepared Ubuntu 24.04 Lima template (`gitterup-base` or a managed release image). Refreshing requires at least 24 GiB free on the build drive (`~/.lima` or `$LIMA_HOME`). Active jobs keep their current image while the replacement builds and verifies.

```sh
gitterup image status
gitterup image update
gitterup image rollback
```

If an interrupted setup left a temporary guest behind, clean it up without starting a download:

```sh
gitterup preflight --cleanup
```

---

## LAN discovery and organization checks (CLI)

```sh
# Scan the local network for managers open for pairing
gitterup discover

# Print GitHub organizations visible to local `gh` CLI (if signed in)
gitterup gh-orgs

# Verify that a GitHub organization exists before starting browser setup
gitterup check-org acme
```

---

## Updating, stopping, and archiving a Mac installation

- **Update:** Open the new `GitterUp.app` on each Mac and choose **Update this Mac**. Wait for active jobs and cleanup to finish before replacing the background service; the previous binary is preserved under `~/Library/Application Support/gitterup/bin/` for fallback.
- **Stop starting at login:** In the macOS menu bar, open **GitterUp → Start at Login…** and confirm. Closing the dashboard window alone leaves the background manager running.
- **Archive & start fresh:** After stopping the login service, reopen GitterUp and choose **Undo setup on this Mac…** to archive the profile under `~/Library/Application Support/gitterup-archive-<number>/profile`. To uninstall, quit GitterUp and move `GitterUp.app` to the Trash.

---

## Packaging & testing

### Build the Apple Silicon preview `.dmg`

```sh
bash desktop/package-macos.sh
# Include bundled ARM64/x64 Linux worker tarball (requires Docker):
bash desktop/package-macos.sh --with-ubuntu
```

The script builds `ui/`, the release `gitterup` binary, and `GitterUp.app`, signs it ad-hoc, creates `GitterUp-preview-arm64.dmg` with a `.sha256` checksum, mounts and simulates a drag-install copy, and verifies dashboard reconnection.

### Core automated tests

```sh
# Frontend typecheck and build
(cd ui && npm ci && npm run check && npm run build)

# Rust unit and integration tests
cargo test --locked

# Desktop crate compile / unit tests
cargo test --manifest-path desktop/Cargo.toml --locked

# Workflow helper tests
node tests/project-workflow.mjs
```

### Optional / environment-specific tests

- **macOS Keychain trial (no network):** `cargo test --locked --bin gitterup keychain_registration_survives_a_new_process -- --ignored`
- **Large catalog benchmark (500 fictional repos, no network):** `python3 tests/overview.py`
- **Disk-full recovery trial (requires Docker):** `sh tests/storage-pressure.sh`
- **Windows Hyper-V trial control-flow tests (requires PowerShell 7):** `pwsh -NoProfile -NonInteractive -File tests/windows-trial.ps1`
