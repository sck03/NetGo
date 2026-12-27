#!/bin/sh
set -eu
[ -n "${NETGO_IMAGE:-}" ] || { echo '设置 NETGO_IMAGE 为构建出的 Rust 镜像摘要' >&2; exit 1; }
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
exec docker compose -f "$base/deploy/container/compose.yml" up -d
