<p align="center">
  <img src="docs/assets/readme-hero.svg" alt="GitterUp: GitHub Actions in disposable VMs on your own computers" width="100%" />
</p>

<p align="center">
  <strong>Self-hosted GitHub Actions on the Macs and PCs you already own.</strong><br />
  Fresh disposable virtual machine per job. Automatic cleanup. Zero runner scripts.
</p>

<p align="center">
  <a href="https://gitterup.com">GitterUp.com</a> &nbsp;·&nbsp;
  <a href="#quick-start">Quick Start</a> &nbsp;·&nbsp;
  <a href="#supported-platforms">Platforms</a> &nbsp;·&nbsp;
  <a href="#how-every-build-runs">How It Works</a> &nbsp;·&nbsp;
  <a href="#security--current-limits">Security</a> &nbsp;·&nbsp;
  <a href="docs/OPERATOR.md">Operator Guide</a>
</p>

<p align="center">
  <strong>Don't want to keep a manager running?</strong> Your own computers still run the builds.<br /><br />
  <a href="https://gitterup.com/contact/"><img src="docs/assets/host-button.svg" alt="Let us host it for you" width="280" height="52" /></a>
</p>

<p align="center">
  <img src="docs/assets/readme-fleet.png" alt="GitterUp Fleet Dashboard running concurrent Linux, macOS, and Windows builds" width="820" />
</p>

---

## Why GitterUp

- **True VM isolation, zero Docker required:** Every build runs inside a fresh throwaway Linux, macOS, or Windows virtual machine cloned from a sealed base image, then deleted on completion.
- **Zero-script desktop apps:** Up-front hardware qualification checks and automated, idempotent base-image setup run right inside the macOS (`GitterUp.app`) and Windows (`GitterUp.exe`) desktop apps.
- **Shared FIFO fleet across your hardware:** Pair extra Macs, Linux machines, and Windows PCs in seconds with automatic LAN discovery and an 8-digit pairing code. Jobs route by OS and architecture automatically.
- **Keep your existing workflows intact:** GitterUp inspects `.github/workflows/*.yml` read-only and generates a minimal `runs-on`-only diff (plus an exact rollback patch) without touching your triggers, secrets, environments, or check names.

---

## Supported Platforms

| Platform | Architectures | Virtualization Backend | Status | Setup Guide |
| --- | --- | --- | --- | --- |
| **Linux** | ARM64, x64 | Apple Virtualization + Lima (macOS) / KVM + QEMU (Linux) | Supported today | [LINUX.md](LINUX.md) |
| **macOS** | ARM64 | Apple Virtualization + Tart (APFS copy-on-write clones) | Supported today | [macos/README.md](macos/README.md) |
| **Windows 11** | x64 | Generation 2 Hyper-V differencing VMs + native System Tray app | Supported today | [windows/README.md](windows/README.md) |
| **Docker Compose Manager** | ARM64, x64 | Optional containerized manager for paired workers | Supported today | [COMPOSE.md](COMPOSE.md) |

---

## How Every Build Runs

<p align="center">
  <img src="docs/assets/readme-lifecycle.svg" alt="Four-stage disposable build lifecycle: Job Queued, Instant Clone, Single-Use JIT, Destroy and Clean" width="100%" />
</p>

In **Connected repositories**, click **Review `runs-on`** next to any repository to generate a minimal unified diff that changes only `runs-on` while keeping triggers, permissions, environments, `secrets`, `id-token` OIDC, and check names untouched:

```yaml
# Normal / pull-request builds
runs-on: [self-hosted, Linux, gitterup]        # or [self-hosted, macOS, ARM64, gitterup]
                                               # or [self-hosted, Windows, X64, gitterup]

# Deploy / OIDC / protected environment builds (separate isolated runner pool)
runs-on: [self-hosted, Linux, gitterup-deploy]
```

---

## Quick Start

### 1. Set up your first Mac (Manager + Worker)

1. **Install GitterUp:** There is no ready-made download yet, so first [build the app from source](#build-from-source). Open the `.dmg` it creates, drag **GitterUp** to **Applications**, and launch it.
2. **Automatic hardware check & setup:** GitterUp checks virtualization, CPU, RAM, and disk space up front, then sets up the sealed Ubuntu 24.04 base image automatically. On Macs with enough disk space, keep **Also set up macOS builds** checked to build the sealed macOS ARM64 base image in the same flow.
3. **Connect GitHub:** Pick a personal account or organization (with automatic `gh` org preloading and inline typo checking), approve the private GitHub App, and pick the repositories to connect. All connected repositories automatically join the shared FIFO queue pool.
4. **Start the fleet dashboard:** Choose **Start at login and open**. Closing the window keeps the manager running quietly in the background.

### 2. Add a Windows 11 PC or a second Mac

1. On your **manager dashboard**, open **Computers** -> **Add computer** -> **Create code** to display a short 8-digit pairing code.
2. On the **second computer**, launch **GitterUp** (`GitterUp.app` on macOS or `GitterUp.exe` on Windows) and choose **Join an existing installation**:
   - **Up-front qualification & guided setup:** GitterUp verifies prerequisites up front (on Windows: 64-bit Pro/Enterprise/Education, virtualization, Hyper-V, `Default Switch`, and sealed `base.vhdx`) and completes preparation directly inside the app.
   - **Live LAN discovery:** GitterUp scans your local network, lists responding managers by name, and pre-fills the local hostname. Pick your manager, enter the 8-digit code, and confirm on the manager dashboard.
3. Start the worker. Paired workers need no GitHub sign-in, show live build activity in their window (and in the Windows System Tray tooltip), and join the shared FIFO pool immediately.

> **Optional manager-only Mac:** During first launch, open **Advanced setup** -> **Manage other computers only** to run the dashboard without storing local build images.

---

## Build from Source

<details>
<summary><strong>Expand build and packaging commands (macOS & Windows)</strong></summary>

### Prerequisites
- Rust toolchain (`cargo`), Node.js with `npm`, and platform build tools (Xcode Command Line Tools on Apple Silicon; MSVC build tools on Windows x64).

### Build UI and CLI
```sh
cd ui
npm ci
npm run check
npm run build
cd ..
cargo build --locked --release
```

### Package macOS `.app` and `.dmg`
```sh
bash desktop/package-macos.sh
```

### Package Windows desktop & System Tray app
```powershell
pwsh -File desktop/package-windows.ps1
```

For CLI monitoring, computer draining/maintenance, base-image refreshes, and test suites, see [docs/OPERATOR.md](docs/OPERATOR.md).

</details>

---

## Security & Current Limits

### Security model
- **Disposable by default:** No build reuses a previous VM, disk, or GitHub Actions runner registration. Personal folders and SSH agents are never mounted into build guests.
- **In-memory JIT tokens:** Single-use GitHub Actions just-in-time runner credentials are streamed over `stdin` directly to the guest and never written to disk.
- **Isolated deploy pool & fork protection:** Fork pull requests are rejected automatically, and `gitterup` vs. `gitterup-deploy` jobs never share a VM or runner registration.
- **Encrypted fleet pairing:** Manager-to-worker pairing uses SPAKE2 verification followed by pinned mutual TLS certificates. GitHub App keys stay in macOS Keychain (or your configured local volume).

### Current limits
- **Container & service jobs:** Workflow jobs declaring `container:` or `services:` blocks are not routed yet.
- **macOS preview signing:** Local macOS preview builds currently use an ad-hoc signature and are not notarized.
- **Administrative scope:** Intended for one administrative owner and trusted private repositories. Anyone with access to the local dashboard session can manage connected repositories and pause or resume computers.

---

## Contributing & License

Bug reports and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

Copyright © 2026 Briskhaven Labs LLC. GitterUp is free software under the [GNU Affero General Public License, version 3](LICENSE). You can use, change and share it. If you let other people use a changed version over a network, you must offer them its source code. Contributions are accepted under the MIT License.
