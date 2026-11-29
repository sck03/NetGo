#!/bin/sh
set -eu
umask 0077
# Drop root before running a public listener, retaining only its bind capability.
bind_service() {
  exec setpriv --reuid 991 --regid 991 --clear-groups --inh-caps +net_bind_service --ambient-caps +net_bind_service "$@"
}
case "${1:-}" in
  management)
    set -a; . /etc/netgo/bootstrap.env; set +a
    export NETGO_NATIVE_SECRET_FILE=/etc/netgo/native.secret NB_DISABLE_GEOLOCATION=true
    exec /opt/netgo/upstream/netbird-server --config /etc/netgo/netbird.yaml ;;
  relay)
    set -a; . /etc/netgo/relay.env; set +a
    bind_service /opt/netgo/upstream/netbird-relay ;;
  gateway)
    export XDG_DATA_HOME=/var/lib/netgo-caddy XDG_CONFIG_HOME=/var/lib/netgo-caddy
    bind_service /opt/netgo/upstream/caddy run --config /etc/netgo/Caddyfile --adapter caddyfile ;;
  router)
    export NB_STATE_DIR=/var/lib/netgo-router NB_LAZY_CONN=false NB_NETGO_ROUTING_PEER=true
    exec /opt/netgo/upstream/netbird --log-file console --config /var/lib/netgo-router/config.json --daemon-addr unix:///run/netgo-router/netbird.sock service run ;;
  helper) exec /opt/netgo/current/netgo-helper -config /etc/netgo/site.json ;;
  server) exec /opt/netgo/current/netgo-server -config /etc/netgo/site.json ;;
  frpc) exec /opt/netgo/upstream/frpc -c /etc/netgo/frpc.toml ;;
  ddns) exec /opt/netgo/current/netgo-ddns -config /etc/netgo/ddns.json ;;
  haproxy) bind_service haproxy -W -db -f /etc/netgo/haproxy.cfg ;;
  *) exec "$@" ;;
esac
