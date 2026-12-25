package session

import (
	"context"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestIdleSweepsSkipGateButStillExpireLeases(t *testing.T) {
	m, g, c, _ := fixture(t)
	lease, err := m.Acquire(context.Background(), c, "p1", 1, false, model.ID())
	if err != nil {
		t.Fatal(err)
	}
	calls := g.calls
	for range 5 {
		if err = m.Sweep(context.Background()); err != nil {
			t.Fatal(err)
		}
	}
	if g.calls != calls {
		t.Fatal("unchanged sweeps applied firewall", g.calls)
	}
	m.Now = func() time.Time { return lease.ExpiresAt.Add(time.Second) }
	if err = m.Sweep(context.Background()); err != nil {
		t.Fatal(err)
	}
	if len(g.leases) != 0 || g.calls != calls+1 {
		t.Fatal("expiry not applied")
	}
}

func TestSweepRetainsAdminUntilLastCredentialExpires(t *testing.T) {
	m, _, _, _ := fixture(t)
	now := m.now()
	if err := m.Store.Update(func(st *model.State) error {
		for _, id := range []string{"active", "expired", "orphan"} {
			st.Devices[id] = model.Device{ID: id, UserID: "u", ClientType: "admin"}
		}
		for _, id := range []string{"active", "expired"} {
			st.Credentials[id] = model.Credential{UserID: "u", DeviceID: id, ExpiresAt: now}
		}
		st.Credentials["second"] = model.Credential{UserID: "u", DeviceID: "active", ExpiresAt: now.Add(time.Hour)}
		st.Operations["due"] = model.Operation{ExpiresAt: now}
		st.Operations["keep"] = model.Operation{ExpiresAt: now.Add(time.Hour)}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if err := m.Sweep(t.Context()); err != nil {
		t.Fatal(err)
	}
	st, err := m.Store.View()
	if err != nil || len(st.Devices) != 3 || st.Devices["active"].ID == "" || len(st.Credentials) != 3 || st.Credentials["second"].DeviceID != "active" || len(st.Operations) != 1 || st.Operations["keep"].ExpiresAt.IsZero() {
		t.Fatal("incorrect admin, credential or operation cleanup", err)
	}
}

func TestOverlayAdmissionWithoutLANResources(t *testing.T) {
	m, _, c, _ := fixture(t)
	if err := m.Store.Update(func(st *model.State) error {
		u := st.Users[c.UserID]
		u.Resources = nil
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	l, err := m.Acquire(context.Background(), c, "p1", 1, false, model.ID())
	if err != nil {
		t.Fatal(err)
	}
	if len(l.Resources) != 0 {
		t.Fatal("overlay admission granted LAN access")
	}
	if _, err = m.Renew(context.Background(), c, l.ID, l.Generation); err != nil {
		t.Fatal(err)
	}
}
