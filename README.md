# GitterUp

Self-hosted GitHub Actions runners on your own hardware, with zero manual runner management.

GitterUp watches your connected GitHub repositories, spins up a fresh disposable Ubuntu virtual machine for each queued job (via Apple Virtualization + Lima on Apple Silicon Macs—no Docker required), registers a single-use GitHub Actions runner, and deletes both the virtual machine and the runner registration as soon as the job finishes.

---

## Quick start (Apple Silicon Mac)

Requirements: Apple Silicon Mac with virtualization enabled, at least 4 CPU cores, 8 GiB RAM, and 24 GiB free disk space.

1. **Install GitterUp**
   - Open the preview `.dmg` (or [build from source](#build-and-package-from-source)), drag **GitterUp** to **Applications**, and launch it.
2. **Prepare this Mac**
   - Choose **Get started** → **Prepare this Mac**.
   - GitterUp downloads Ubuntu 24.04 and standard runner tools (including `git`, `curl`, `jq`, `zip`, `unzip`, `gh`, and the GitHub Actions runner), verifies isolation with a quick sample build, and saves a clean base template. Personal folders and SSH agents are never mounted into build guests.
3. **Connect GitHub**
   - Choose a personal account or an organization. If the GitHub CLI (`gh`) is installed and signed in, GitterUp preloads your organizations into a selector; before opening a browser, GitterUp checks that the organization exists so typos are caught inline.
   - Confirm creating the private GitHub App and install it on the private repositories you want to share. The app’s private key stays in macOS Keychain.
4. **Start the fleet dashboard**
   - Choose **Start at login and open**. The manager runs in the background even after you close the desktop window.
   - All connected repositories automatically join one shared **FIFO queue pool**—no per-repo "Turn on" setup needed.
5. **Route existing workflows (`runs-on` only)**
   - In **Connected repositories**, click **Review `runs-on`** next to any repository (for example `acme/web-app`).
   - GitterUp inspects `.github/workflows/*.yml` read-only and generates a minimal unified diff (plus an exact rollback patch) that changes **only `runs-on`** while preserving all triggers, steps, permissions, environments, and check names:
     - Normal / pull-request jobs → `[self-hosted, Linux, gitterup]`
     - Deployment / OIDC (`id-token`) / protected environment jobs → `[self-hosted, Linux, gitterup-deploy]`
   - Review and apply the diff in your normal pull-request flow. When GitHub queues a matching job, GitterUp claims it automatically, runs it in a fresh VM, and cleans up.

---

## Add a second Mac (shared FIFO pool)

You can pair additional Macs so queued jobs automatically run on whichever computer is free:

1. On your **manager dashboard**, open **Computers** → **Add computer** → **Create code** to display an 8-digit pairing code.
2. On the **second Mac**, open GitterUp and choose **Join an existing installation** → **Prepare this Mac**.
3. GitterUp scans your local network automatically, lists responding managers by name, and pre-fills the second Mac’s hostname. Select your manager, enter the 8-digit pairing code, and confirm on the manager dashboard.
4. Choose **Start worker at login**. The second Mac needs no GitHub sign-in and automatically joins the shared FIFO pool for your connected repositories.

---

## Optional deployment modes

- **Dedicated dashboard Mac (manager-only):** On first launch, open **Advanced setup** → **Manage other computers only** to skip the local Linux image and dispatch all jobs to paired workers.
- **Ubuntu Linux workers (ARM64 or x64):** See [LINUX.md](LINUX.md).
- **Docker Compose manager:** See [COMPOSE.md](COMPOSE.md) to run the manager in a container alongside paired workers.

---

## Build and package from source

Prerequisites: Rust toolchain, Node.js with npm, and Xcode Command Line Tools on Apple Silicon.

```sh
cd ui
npm ci
npm run check
npm run build
cd ..
cargo build --locked --release
```

To build and verify the Apple Silicon macOS preview `.app` and `.dmg`:

```sh
bash desktop/package-macos.sh
```

See [docs/OPERATOR.md](docs/OPERATOR.md) for CLI monitoring, computer maintenance/draining, base image refreshes, uninstall/archive steps, and test suites.

---

## Current support & limits

- **Supported today:**
  - Apple Silicon macOS managers and workers running disposable Ubuntu 24.04 ARM64 VMs.
  - Paired Ubuntu Linux workers (ARM64 and x64).
  - Existing GitHub Actions workflows (including `push`, `pull_request`, `workflow_dispatch`, multi-job workflows, `secrets`, `id-token` OIDC, and `environment` jobs) routed via `[self-hosted, Linux, gitterup]` or `[self-hosted, Linux, gitterup-deploy]`.
  - Fork pull requests are rejected automatically; `gitterup` and `gitterup-deploy` jobs never share a runner registration or VM.
- **In progress / deferred:**
  - Windows x64 disposable workers (see [windows/README.md](windows/README.md) for the Hyper-V guest lab).
  - Native macOS build guests (see [macos/README.md](macos/README.md)).
  - Container/service jobs (`container:` / `services:` in workflow YAML).
  - Local macOS preview builds currently use an ad-hoc signature and are not notarized.
- **Trust model:** Single-tenant—intended for one administrative owner and trusted private repositories. Anyone with access to the local dashboard session can manage connected repositories and pause or resume computers.
