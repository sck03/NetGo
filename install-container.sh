#!/usr/bin/env bash
set -euo pipefail
if [[ $(id -u) != 0 || $(uname -s) != Linux ]]; then
  echo '请在 Debian 12/13 主机以 root 运行。' >&2; exit 1
fi
image=${NETGO_IMAGE:-ghcr.io/sck03/netgo-server:v0.3.0-dev}
action=${1:-install}
if (($#)); then shift; fi
case "$action" in
  uninstall) exec /opt/netgo/container/netgoctl server uninstall --yes "$@" ;;
  start) exec /opt/netgo/container/netgoctl server container-start "$@" ;;
  install) ;;
  *) echo '用法：install-container.sh [install|start|uninstall]' >&2; exit 2 ;;
esac
docker compose version >/dev/null
[[ $image == ghcr.io/*:* || $image == ghcr.io/*@sha256:* ]] || { echo '需要明确的 GHCR 镜像版本或摘要' >&2; exit 2; }
temporary=$(mktemp -d -t netgo-container.XXXXXXXX)
container_id=''
cleanup() {
  if [[ -n $container_id ]]; then docker rm "$container_id" >/dev/null || true; fi
  rm -f -- "$temporary/netgoctl"
  rmdir -- "$temporary" || true
}
trap cleanup EXIT
docker pull "$image"
container_id=$(docker create "$image")
docker cp "$container_id:/opt/netgo/current/netgoctl" "$temporary/netgoctl"
chmod 700 "$temporary/netgoctl"
"$temporary/netgoctl" server install-container --image "$image" "$@"
