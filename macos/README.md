# macOS ARM64 Build VMs (Tart)

GitterUp can run disposable **macOS ARM64** GitHub Actions jobs on Apple Silicon Macs using [Tart](https://github.com/openai/tart) (built on Apple Virtualization.framework), alongside its existing Linux ARM64 VMs (Lima).

Each job boots a fresh APFS copy-on-write clone of `gitterup-macos-base`, registers a single-use GitHub Actions JIT runner (`[self-hosted, macOS, ARM64, gitterup]`), runs the job, and deletes the clone as soon as the job finishes.

## Requirements

- Apple Silicon Mac (`arm64`) running macOS 14+ (recommended: 16 GB+ RAM, 40+ GB free APFS space).
- No Xcode, Homebrew, Apple ID, or manual macOS Setup Assistant (OOBE) required.

## 1. Prepare the Base Image (Hands-Free)

Run once on any Apple Silicon Mac you want to serve macOS builds:

```sh
./macos/prepare-base.sh
```

What it does automatically:

1. Finds `tart` (or downloads the official signed `tart.app` bundle into `~/Library/Application Support/gitterup/tools/` if not installed).
2. Pulls `ghcr.io/cirruslabs/macos-tahoe-base:latest` and clones it to `gitterup-macos-base`.
3. Boots the VM headlessly, installs the official `actions-runner-osx-arm64` release into `$HOME/actions-runner`, and verifies `Runner.Listener`, `git`, and `curl`.
4. Cleanly shuts down and seals `gitterup-macos-base`.

### Optional: Use an Xcode Base Image

Pass `--source` to build the base image from a different Tart OCI image (for example, an image with Xcode preinstalled):

```sh
./macos/prepare-base.sh --source ghcr.io/cirruslabs/macos-tahoe-xcode:latest --force
```

## 2. Automatic Fleet Discovery

As soon as `gitterup-macos-base` exists on an Apple Silicon Mac (either the manager Mac itself or a paired Mac worker), GitterUp automatically advertises **`Linux + macOS · ARM64`** in the dashboard. Macs without `gitterup-macos-base` continue advertising **`Linux · ARM64`** only.

## 3. Route macOS Workflows

Update `runs-on` on macOS jobs (or use **Review `runs-on`** in the dashboard):

```yaml
jobs:
  build-macos:
    runs-on: [self-hosted, macOS, ARM64, gitterup]
    steps:
      - uses: actions/checkout@v4
      - run: sw_vers && uname -m && git --version
```

For privileged or deployment jobs, use `[self-hosted, macOS, ARM64, gitterup-deploy]`.

## Environment Overrides

- `GITTERUP_TART` — explicit path to the `tart` executable.
- `GITTERUP_MACOS_SOURCE` — default OCI source image for `prepare-base.sh`.
- `GITTERUP_MACOS_IMAGE` — local base VM name (default: `gitterup-macos-base`).
- `TART_HOME` — custom Tart VM storage directory (default: `~/.tart`).
