package session

import (
	"context"
	"netgo/internal/gateway"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestResourceMetadataAndNoopRetainLease(t *testing.T) {
	m, g, c, _ := fixture(t)
	lease, err := m.Acquire(context.Background(), c, "p1", 1, false, model.ID())
	if err != nil {
		t.Fatal(err)
	}
	for _, change := range []string{"same", "rename", "ports"} {
		err = m.MutateResource(context.Background(), "nas", func(st *model.State) error {
			r := st.Resources["nas"]
			if change == "rename" {
				r.Name = "Renamed"
			}
			if change == "ports" {
				r.Ports = append(r.Ports, r.Ports...)
			}
			st.Resources[r.ID] = r
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
		if _, err = m.Store.Lease(t.Context(), lease.ID); err != nil || len(g.leases) != 1 {
			t.Fatal(change, "revoked lease", err)
		}
	}
	if err = m.MutateResource(context.Background(), "nas", func(st *model.State) error {
		r := st.Resources["nas"]
		r.Enabled = false
		st.Resources[r.ID] = r
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if _, err = m.Store.Lease(t.Context(), lease.ID); err == nil || len(g.leases) != 0 {
		t.Fatal("authority change retained lease", err)
	}
}

func TestResourceRenameThenRenewPreservesInstalledFlows(t *testing.T) {
	m, _, c, _ := fixture(t)
	cleared, applied := 0, 0
	m.Gate = &gateway.NFT{Interface: "wt0", LANInterface: "eth0", Overlay: "100.96.0.0/16", Now: func() time.Time { return m.now() },
		Run:       func(context.Context, string) error { applied++; return nil },
		Conntrack: func(context.Context, string) error { cleared++; return nil }}
	lease, err := m.Acquire(t.Context(), c, "p1", 1, false, model.ID())
	if err != nil {
		t.Fatal(err)
	}
	if err = m.MutateResource(t.Context(), "nas", func(st *model.State) error {
		r := st.Resources["nas"]
		r.Name, r.EditToken = "New label", model.ID()
		st.Resources[r.ID] = r
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	before := applied
	now := m.now().Add(time.Second)
	m.Now = func() time.Time { return now }
	renewed, err := m.Renew(t.Context(), c, lease.ID, lease.Generation)
	if err != nil {
		t.Fatal(err)
	}
	if cleared != 1 || applied != before+1 || renewed.Resources[0].Name != "New label" {
		t.Fatalf("metadata renewal disturbed flows: clears=%d applies=%d lease=%+v", cleared, applied-before, renewed)
	}
}
