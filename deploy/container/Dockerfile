# syntax=docker/dockerfile:1
FROM node:26.15.1-bookworm-slim AS web
WORKDIR /src
ENV npm_config_cache=/src/.cache/npm
COPY package.json package-lock.json tsconfig.json vite.config.ts ./
COPY apps/ui apps/ui
COPY packages/ui packages/ui
RUN npm ci --ignore-scripts && npm run build

FROM rust:1.101.0-slim-trixie AS build
WORKDIR /src
ENV CARGO_HOME=/src/.cache/cargo CARGO_TARGET_DIR=/src/.cache/target TMPDIR=/src/.cache/tmp
RUN mkdir -p .cache/tmp && apt-get update && apt-get install -y --no-install-recommends python3 cmake ninja-build build-essential ca-certificates git && rm -rf /var/lib/apt/lists/*
COPY . .
COPY --from=web /src/apps/ui/dist apps/ui/dist
RUN cargo build --locked --release -p netgo-service
RUN python3 -B -c 'import runpy,platform; m=runpy.run_path("scripts/build-rust.py"); m["rathole"]("arm64" if platform.machine()=="aarch64" else "amd64")'
RUN mkdir /out && cp .cache/target/release/netgo-server .cache/target/release/netgo-helper .cache/target/release/netgoctl .cache/target/release/netgo-ddns .cache/target/release/netgo-dns-hook .cache/target/release/netgo-relay /out/ && cp .tools/rathole/*/rathole /out/ && cp THIRD_PARTY_NOTICES.md /out/

FROM debian:13-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates nftables iproute2 util-linux && groupadd --system --gid 991 netgo && useradd --system --uid 991 --gid 991 --home-dir /var/lib/netgo --shell /usr/sbin/nologin netgo && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /opt/netgo/
COPY --chmod=0755 deploy/container/entrypoint.sh /usr/local/bin/netgo-entrypoint
ENV PATH=/opt/netgo:$PATH
ENTRYPOINT ["/usr/local/bin/netgo-entrypoint"]
CMD ["server"]
