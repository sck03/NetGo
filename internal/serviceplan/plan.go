// Package serviceplan defines service ownership and dependency order independently
// of systemd, Compose and the transactions that operate them.
package serviceplan

import "netgo/internal/site"

const DDNS = "netgo-ddns"

func Core() []string {
	return []string{"netbird-server", "netbird-relay", "netgo-caddy", "netgo-bypass", "netgo-helper", "netgo-router", "netgo-server"}
}

func All() []string {
	return append(Core(), "netgo-frpc", "netgo-haproxy", DDNS, "netgo-relay-redirect")
}

func Desired(c site.Config) []string {
	units := Core()
	if len(c.Auxiliaries) > 0 {
		units = append(units, "netgo-frpc")
	}
	if c.Deployment.Mode == "443" {
		units = append(units, "netgo-relay-redirect", "netgo-haproxy")
	}
	return units
}

// Independent services keep their operator-selected state across site changes.
func Independent(unit string) bool { return unit == DDNS }

// Release lists writers and product processes in startup order. Optional services
// are added only if running; changing binaries must not activate an unused service.
func Release() []string {
	return []string{"netbird-server", "netgo-router", "netgo-helper", "netgo-server"}
}

func Reverse(units []string) []string {
	result := make([]string, len(units))
	for i, unit := range units {
		result[len(units)-1-i] = unit
	}
	return result
}
