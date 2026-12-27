#!/bin/sh
set -eu
umask 027
case "${1:-}" in
  server) exec netgo-server --config /etc/netgo/site.json ;;
  helper) exec netgo-helper --config /etc/netgo/site.json --allow-uid 991 ;;
  rathole) exec rathole /etc/netgo/rathole.toml ;;
  ddns) exec netgo-ddns --config /etc/netgo/ddns.json ;;
  *) exec "$@" ;;
esac
