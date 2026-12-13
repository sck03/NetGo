#!/bin/sh
# From the repository root, pass a local image and a native Linux test binary.
set -eu
image=${1:?image required}
binary=${2:?path to compiled container_smoke test required}
NETGO_IMAGE="$image" docker compose -f deploy/container/compose.yml --profile managed config --quiet
docker run --rm --pull never --network none --read-only --user 991:991 \
  --cap-drop ALL --security-opt no-new-privileges --env NETGO_RUNTIME=compose \
  --tmpfs /etc/netgo:uid=991,gid=991,mode=0700 \
  --tmpfs /var/lib/netgo:uid=991,gid=991,mode=0700 \
  --tmpfs /run/netgo-helper:uid=991,gid=991,mode=0700 \
  --mount "type=bind,src=$PWD/examples/site.json,dst=/etc/netgo/site.json,readonly" \
  --mount "type=bind,src=$(realpath "$binary"),dst=/smoke,readonly" \
  --entrypoint /smoke "$image" -test.v -test.timeout=60s
