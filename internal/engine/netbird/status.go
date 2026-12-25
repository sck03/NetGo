package netbird

import (
	"netgo/internal/site"
	"strings"
)

// RX/TX are gateway counters. TotalRX/TotalTX include every reported peer,
// including the gateway. These are current engine counters, not lifetime usage.
type DataStatus struct {
	State      string `json:"state"`
	Path       string `json:"path"`
	IP         string `json:"ip"`
	Relay      string `json:"relay"`
	RX         int64  `json:"rx"`
	TX         int64  `json:"tx"`
	TotalRX    int64  `json:"total_rx"`
	TotalTX    int64  `json:"total_tx"`
	StatsStale bool   `json:"stats_stale,omitempty"`
}

func (s *DataStatus) ObservePeer(p *site.Profile, address string, connected, relayed bool, relay string, rx, tx int64) {
	s.TotalRX += rx
	s.TotalTX += tx
	ip, _, _ := strings.Cut(address, "/")
	if ip == "" || ip != p.GatewayIP {
		return
	}
	s.RX, s.TX = rx, tx
	if !connected {
		return
	}
	s.Path = "direct"
	if relayed {
		s.Path, s.Relay = "relay_unknown", relay
		if relayMatches(relay, p.LocalRelay) {
			s.Path = "local_relay"
		} else if relayMatches(relay, p.AuxiliaryRelay) {
			s.Path = "auxiliary_relay"
		}
	}
}
