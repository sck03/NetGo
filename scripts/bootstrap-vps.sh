#!/bin/sh
set -eu
exec "$(dirname "$0")/../install-vps.sh" "$@"
