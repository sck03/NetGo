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
RUN cargo build --locked --profile server -p netgo-service \
    --bin netgo-server --bin netgo-helper --bin netgoctl --bin netgo-ddns --bin netgo-dns-hook
RUN mkdir /out && cp .cache/target/server/netgo-server .cache/target/server/netgo-helper .cache/target/server/netgoctl .cache/target/server/netgo-ddns .cache/target/server/netgo-dns-hook THIRD_PARTY_NOTICES.md /out/

FROM debian:13-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates nftables iproute2 util-linux && groupadd --system --gid 991 netgo && useradd --system --uid 991 --gid 991 --home-dir /var/lib/netgo --shell /usr/sbin/nologin netgo && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /opt/netgo/
COPY --chmod=0755 deploy/container/entrypoint.sh /usr/local/bin/netgo-entrypoint
ENV PATH=/opt/netgo:$PATH
ENTRYPOINT ["/usr/local/bin/netgo-entrypoint"]
CMD ["server"]
