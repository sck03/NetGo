# syntax=docker/dockerfile:1
FROM debian:13-slim AS build
ARG TARGETARCH
ARG NETGO_VERSION
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git python3 build-essential pkg-config libssl-dev xz-utils \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY upstream/versions.lock.json upstream/versions.lock.json
COPY scripts/container-toolchain.py scripts/container-toolchain.py
RUN python3 scripts/container-toolchain.py "$TARGETARCH" /opt/toolchain
ENV PATH="/opt/toolchain/go/bin:/opt/toolchain/node/bin:${PATH}"
COPY . .
RUN --mount=type=cache,target=/root/go/pkg/mod --mount=type=cache,target=/root/.cache/go-build \
    --mount=type=cache,target=/root/.npm \
    npm ci --no-fund && npm run build \
    && node --test tests/frontend/sessions.test.mjs tests/frontend/remote-revocation.test.mjs \
    && go test ./internal/node ./internal/operations ./internal/accounts ./internal/engine/netbird ./internal/backup ./internal/deployment ./internal/diagnostics ./internal/ipc \
    && bash scripts/build.sh --skip-frontend --skip-checks \
    && bash scripts/build-upstream.sh \
    && python3 scripts/container-stage.py "$TARGETARCH" /out

FROM debian:13-slim
ARG NETGO_VERSION
ARG SOURCE_REVISION
LABEL org.opencontainers.image.title="NetGo server" \
      org.opencontainers.image.source="https://github.com/sck03/NetGo" \
      org.opencontainers.image.version="$NETGO_VERSION" \
      org.opencontainers.image.revision="$SOURCE_REVISION"
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates nftables conntrack iproute2 haproxy openssl libsqlite3-0 util-linux \
    && groupadd --system --gid 991 netgo \
    && useradd --system --uid 991 --gid netgo --home-dir /var/lib/netgo --shell /usr/sbin/nologin netgo \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /opt/netgo/
COPY --chmod=0755 deploy/container/entrypoint.sh /usr/local/bin/netgo-entrypoint
ENV NETGO_RUNTIME=compose PATH="/opt/netgo/current:/opt/netgo/upstream:${PATH}"
ENTRYPOINT ["/usr/local/bin/netgo-entrypoint"]
CMD ["server"]
