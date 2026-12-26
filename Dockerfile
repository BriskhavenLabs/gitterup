# Native packages build without processor emulation. Universal packages
# additionally compile the worker for the other supported processor.
ARG ARM_PLATFORM=linux/arm64
ARG X64_PLATFORM=linux/amd64
FROM node:26-alpine AS web
WORKDIR /web
COPY ui/package*.json ./
RUN npm ci
COPY ui/ ./
RUN npm run build

FROM rust:1.99.1-trixie AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/main.rs && cargo fetch --locked
COPY . .
COPY --from=web /web/dist ui/dist
ARG TARGETARCH
RUN --mount=type=cache,id=gitterup-${TARGETARCH},sharing=locked,target=/build/target \
    cargo clean --release -p gitterup && \
    cargo build --locked --release && cp target/release/gitterup /usr/local/bin/

# Package only the three worker files, before any installation is configured.
FROM build AS package-native
RUN mkdir gitterup-worker && \
    install -m 755 /usr/local/bin/gitterup linux/install-worker.sh gitterup-worker/ && \
    install -m 644 linux/gitterup-worker.service gitterup-worker/ && \
    mkdir /packages && tar --owner=0 --group=0 -czf /packages/worker.tar.gz gitterup-worker

# Reuse the manager binary on the matching platform. The other build
# consumes exactly the same source and dashboard assets, with its own cache.
FROM --platform=$ARM_PLATFORM rust:1.99.1-trixie AS worker-arm
ARG TARGETARCH
WORKDIR /build
COPY --from=build /build/ ./
COPY --from=build /usr/local/bin/gitterup /worker
RUN --mount=type=cache,id=gitterup-arm64,sharing=locked,target=/build/target \
    if [ "$TARGETARCH" != arm64 ]; then cargo clean --release -p gitterup && \
    cargo build --locked --release && cp target/release/gitterup /worker; fi

FROM --platform=$X64_PLATFORM rust:1.99.1-trixie AS worker-x64
ARG TARGETARCH
WORKDIR /build
COPY --from=build /build/ ./
COPY --from=build /usr/local/bin/gitterup /worker
RUN --mount=type=cache,id=gitterup-amd64,sharing=locked,target=/build/target \
    if [ "$TARGETARCH" != amd64 ]; then cargo clean --release -p gitterup && \
    cargo build --locked --release && cp target/release/gitterup /worker; fi

FROM build AS package-universal
COPY --from=worker-arm /worker gitterup-worker/bin/aarch64/gitterup
COPY --from=worker-x64 /worker gitterup-worker/bin/x86_64/gitterup
RUN test "$(od -An -tu2 -j18 -N2 gitterup-worker/bin/aarch64/gitterup | tr -d ' ')" = 183 && \
    test "$(od -An -tu2 -j18 -N2 gitterup-worker/bin/x86_64/gitterup | tr -d ' ')" = 62 && \
    install -m 755 linux/install-worker.sh gitterup-worker/ && \
    install -m 644 linux/gitterup-worker.service gitterup-worker/ && \
    mkdir /packages && tar --format=ustar --owner=0 --group=0 --numeric-owner \
    -czf /packages/universal.tar.gz gitterup-worker

# A Mac build can export just the installer without any manager layers.
FROM scratch AS ubuntu-installer
COPY --from=package-universal /packages/universal.tar.gz /

FROM scratch AS linux-worker
COPY --from=build /usr/local/bin/gitterup /
COPY linux/install-worker.sh linux/gitterup-worker.service /

FROM debian:13-slim AS runtime
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /usr/local/bin/gitterup /usr/local/bin/
RUN install -d -m 0700 -o 10001 -g 10001 /data /keys
USER 10001:10001
ENTRYPOINT ["gitterup","--data","/data","serve","--container"]

FROM runtime AS manager-universal
COPY --from=package-universal /packages/ /opt/

# Plain docker build stays native even if the builder has no emulation.
FROM runtime AS manager-native
COPY --from=package-native /packages/ /opt/
