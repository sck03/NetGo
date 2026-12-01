package gateway

import (
	"errors"
	"fmt"
	"net/netip"
	"netgo/internal/model"
	"netgo/internal/site"
	"sort"
	"strings"
	"time"
)

func validateBypass(iface, lan, overlay string, local []string, bypass site.Bypass, leases []model.Lease, now time.Time) error {
	if err := bypass.Validate(local, overlay); err != nil {
		return err
	}
	if !site.ValidID(iface) || !site.ValidID(lan) || iface == lan {
		return errors.New("invalid interface")
	}
	pool, err := netip.ParsePrefix(overlay)
	if err != nil || !pool.Addr().Is4() {
		return errors.New("invalid overlay")
	}
	seen := make(map[string]bool, len(leases))
	for _, lease := range leases {
		ttl := int(lease.ExpiresAt.Sub(now).Seconds())
		if ttl <= 0 {
			continue
		}
		if ttl > 120 {
			return errors.New("lease exceeds 120 seconds")
		}
		ip, err := netip.ParseAddr(lease.IP)
		if err != nil || !pool.Contains(ip) || seen[lease.IP] {
			return errors.New("invalid/duplicate lease IP")
		}
		seen[lease.IP] = true
		for _, resource := range lease.Resources {
			if resource.Enabled {
				if err := site.ValidateResource(resource, overlay); err != nil {
					return err
				}
			}
		}
	}
	return nil
}

// RenderBypass replaces only the owned table, atomically. Timeouts remain effective if
// both the application and helper crash. The early drop also covers established flows.
func RenderBypass(iface, lan, overlay string, local []string, bypass site.Bypass, leases []model.Lease, now time.Time) (string, error) {
	if err := validateBypass(iface, lan, overlay, local, bypass, leases, now); err != nil {
		return "", err
	}
	var b strings.Builder
	fmt.Fprintf(&b, "add table inet netgo { comment %q; }\nflush table inet netgo\n", Owner)
	fmt.Fprintln(&b, "add set inet netgo active4 { type ipv4_addr; flags timeout; }")
	// flush table clears rules, but leaves set elements and their old timeouts.
	// Replace memberships within this same atomic batch on every renewal/revoke.
	fmt.Fprintln(&b, "flush set inet netgo active4")
	fmt.Fprintln(&b, "add chain inet netgo input { type filter hook input priority -150; policy accept; }")
	fmt.Fprintln(&b, "add chain inet netgo forward { type filter hook forward priority -150; policy accept; }")
	fmt.Fprintln(&b, "add chain inet netgo resources")
	fmt.Fprintf(&b, "add rule inet netgo input iifname %q ip saddr @active4 jump resources\n", iface)
	fmt.Fprintf(&b, "add rule inet netgo input iifname %q counter drop\n", iface)
	if bypass.Enabled {
		fmt.Fprintf(&b, "add set inet netgo nonpublic4 { type ipv4_addr; flags interval; auto-merge; }\nflush set inet netgo nonpublic4\nadd element inet netgo nonpublic4 { %s }\n", strings.Join(append(append([]string(nil), NonPublicIPv4...), local...), ", "))
		fmt.Fprintln(&b, "add set inet netgo internet4 { type ipv4_addr; flags timeout; }\nflush set inet netgo internet4")
		fmt.Fprintln(&b, "add chain inet netgo internet")
		for _, dns := range bypass.DNS {
			fmt.Fprintf(&b, "add rule inet netgo internet ip daddr %s meta l4proto { tcp, udp } th dport 53 counter accept\n", dns)
		}
		if bypass.FakeIPCIDR != "" {
			fmt.Fprintf(&b, "add rule inet netgo internet ip daddr %s meta l4proto { tcp, udp } counter accept\n", bypass.FakeIPCIDR)
		}
		fmt.Fprintln(&b, "add rule inet netgo internet ip daddr @nonpublic4 return\nadd rule inet netgo internet meta l4proto { tcp, udp, icmp } counter accept")
		fmt.Fprintln(&b, "add chain inet netgo egress { type nat hook postrouting priority 99; policy accept; }")
		fmt.Fprintf(&b, "add rule inet netgo egress iifname %q oifname %q ip saddr @internet4 masquerade\n", iface, lan)
	}
	fmt.Fprintf(&b, "add rule inet netgo forward iifname %q oifname %q ip saddr @active4 jump resources\n", iface, lan)
	fmt.Fprintf(&b, "add rule inet netgo forward iifname %q counter drop\n", iface)
	fmt.Fprintf(&b, "add rule inet netgo forward oifname %q ip daddr @active4 ct state established,related accept\n", iface)
	fmt.Fprintf(&b, "add rule inet netgo forward oifname %q counter drop\n", iface)
	leases = append([]model.Lease(nil), leases...)
	sort.Slice(leases, func(i, j int) bool { return leases[i].ID < leases[j].ID })
	for _, l := range leases {
		ttl := int(l.ExpiresAt.Sub(now).Seconds())
		if ttl <= 0 {
			continue
		}
		ip, _ := netip.ParseAddr(l.IP)
		fmt.Fprintf(&b, "add element inet netgo active4 { %s timeout %ds }\n", ip, ttl)
		internetAdded := false
		for _, r := range l.Resources {
			if !r.Enabled {
				continue
			}
			if r.Protocol == "internet" {
				if bypass.Enabled && !internetAdded {
					fmt.Fprintf(&b, "add element inet netgo internet4 { %s timeout %ds }\nadd rule inet netgo resources ip saddr %s jump internet\n", ip, ttl, ip)
					internetAdded = true
				}
				continue
			}
			fmt.Fprintf(&b, "add rule inet netgo resources ip saddr %s ip daddr %s ", ip, r.CIDR)
			if r.Protocol == "icmp" {
				fmt.Fprint(&b, "ip protocol icmp ")
			} else {
				ports := make([]string, len(r.Ports))
				for i, p := range r.Ports {
					ports[i] = fmt.Sprint(p)
				}
				fmt.Fprintf(&b, "%s dport { %s } ", r.Protocol, strings.Join(ports, ", "))
			}
			fmt.Fprintln(&b, "counter accept")
		}
	}
	return b.String(), nil
}
