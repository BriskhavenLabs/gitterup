#!/usr/bin/env bash
# Run the tests for this repository in a disposable Linux guest.
set -euo pipefail

node tests/project-workflow.mjs

echo "Checking the interface"
(
  cd ui
  npm ci --no-fund --no-audit
  npm run check
  npm run build
)

echo "Installing Rust"
(
  cd "$RUNNER_TEMP"
  arch=$(uname -m)
  case "$arch" in
    aarch64) digest=62688ed6e38d7331725d3d7d6029811188350be85d74f07f6edf22929a8a9125 ;;
    x86_64) digest=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13 ;;
    *) exit 1 ;;
  esac
  curl -fsSL --retry 3 "https://static.rust-lang.org/rustup/archive/1.29.4/$arch-unknown-linux-gnu/rustup-init" -o rustup-init
  echo "$digest  rustup-init" | sha256sum -c -
  chmod +x rustup-init
  ./rustup-init -y --profile minimal --default-toolchain 1.99.1 --no-modify-path
)
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_BUILD_JOBS=2
echo "Testing and building the manager"
cargo test --locked
cargo build --locked
target/debug/gitterup --version
