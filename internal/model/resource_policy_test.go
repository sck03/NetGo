package model

import (
	"encoding/json"
	"testing"
	"time"
)

func TestLeaseAccessIgnoresOnlyPresentationAndEquivalentOrdering(t *testing.T) {
	a := Lease{ID: "lease", UserID: "user", DeviceID: "device", PeerID: "peer", IP: "100.96.0.2", Generation: 1,
		Resources: []Resource{{ID: "web", Protocol: "tcp", Ports: []uint16{80, 443}, Enabled: true}, {ID: "ping", Protocol: "icmp", Enabled: true}}}
	b := a
	b.ExpiresAt = time.Now()
	b.Resources = []Resource{a.Resources[1], a.Resources[0]}
	b.Resources[0].Name, b.Resources[0].EditToken = "New name", "edit"
	b.Resources[0].Ports = []uint16{}
	b.Resources[1].Ports = []uint16{443, 80, 443}
	if !a.SameAccess(b) {
		t.Fatal("equivalent access rejected")
	}
	x, _ := json.Marshal(ResourcePolicies(a.Resources))
	y, _ := json.Marshal(ResourcePolicies(b.Resources))
	if string(x) != string(y) {
		t.Fatal("equivalent access has different fingerprint", string(x), string(y))
	}
	b.Generation++
	if a.SameAccess(b) {
		t.Fatal("identity fence ignored")
	}
	b.Generation--
	b.Resources[0].Enabled = false
	if a.SameAccess(b) {
		t.Fatal("revocation ignored")
	}
}
