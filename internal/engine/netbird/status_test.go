package netbird

import (
	"netgo/internal/site"
	"testing"
)

func TestGatewayAndTotalCounters(t *testing.T) {
	p := site.Profile{GatewayIP: "100.96.0.1", LocalRelay: "rels://lan:1234", AuxiliaryRelay: "rels://aux:1234"}
	for _, c := range []struct {
		connected, relayed bool
		address, want      string
	}{
		{false, true, "", "negotiating"}, {true, false, "", "direct"}, {true, true, "", "relay_unknown"},
		{true, true, "lan:1234", "local_relay"}, {true, true, "aux:1234", "auxiliary_relay"},
	} {
		s := DataStatus{Path: "negotiating"}
		s.ObservePeer(&p, "100.96.0.1/32", c.connected, c.relayed, c.address, 11, 22)
		s.ObservePeer(&p, "100.96.0.2", true, false, "", 5, 6)
		if s.Path != c.want || s.RX != 11 || s.TX != 22 || s.TotalRX != 16 || s.TotalTX != 28 {
			t.Fatal(s)
		}
	}
}
