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

FROM scratch AS linux-worker
COPY --from=build /usr/local/bin/gitterup /
COPY linux/install-worker.sh linux/gitterup-worker.service /

FROM debian:13-slim
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /usr/local/bin/gitterup /usr/local/bin/
RUN install -d -m 0700 -o 10001 -g 10001 /data /keys
USER 10001:10001
ENTRYPOINT ["gitterup","--data","/data","serve","--container"]
