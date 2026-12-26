#!/bin/sh
# Run from the project root with Docker BuildKit. Only the 8 MiB memory drive
# is filled. The test uses a local stand-in for GitHub and the worker.
set -eu
{
    sed '/^RUN --mount=type=cache/,$d' Dockerfile
    cat <<'BUILD'
ARG TRIAL
RUN --mount=type=cache,id=gitterup-${TARGETARCH},sharing=locked,target=/build/target --mount=type=tmpfs,target=/trial,size=8388608 \
    LIMA_HOME=/trial cargo test --release --locked --bin gitterup cleanup_survives_full_storage -- --ignored --nocapture > /tmp/result && cat /tmp/result && grep -q "1 passed" /tmp/result
BUILD
} | docker build --output type=cacheonly --build-arg TRIAL="$(date +%s)" --progress=plain -f - .
