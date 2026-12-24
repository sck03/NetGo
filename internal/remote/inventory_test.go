package remote

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"netgo/internal/model"
	"os"
	"reflect"
	"slices"
	"testing"
	"time"
)

func TestDiscoveryAndRunningSessionUseCurrentLeaseIdentity(t *testing.T) {
	f := setup(t)
	r := f.acquire(t).Session
	st, err := f.m.Store.View()
	if err != nil {
		t.Fatal(err)
	}
	r = st.RemoteSessions[r.ID]
	h := st.Devices[r.HostID]
	if !f.m.valid(&st, r, f.now) || !leasedDevices(&st, f.now)[h.ID] {
		t.Fatal("fixture not active")
	}
	for _, change := range []func(*model.Device){
		func(d *model.Device) { d.PeerID += "-changed" },
		func(d *model.Device) { d.IP += "-changed" },
		func(d *model.Device) { d.DeletePending = true },
	} {
		changed := h
		change(&changed)
		st.Devices[h.ID] = changed
		_, ok := activeLease(&st, h.ID, f.now)
		if ok || leasedDevices(&st, f.now)[h.ID] || f.m.valid(&st, r, f.now) {
			t.Fatal("stale identity accepted")
		}
	}
}

func TestNativeInventoryContract(t *testing.T) {
	data, err := os.ReadFile("../../tests/contracts/remote-inventory.json")
	if err != nil {
		t.Fatal(err)
	}
	var page Inventory
	if err := json.Unmarshal(data, &page); err != nil {
		t.Fatal(err)
	}
	if page.NextAfter != "e" || page.NextGeneration != 7 || len(page.Hosts) != 4 ||
		!page.Hosts[0].RequireConsent || page.Hosts[1].RequireConsent ||
		page.Hosts[2].ConnectError != ErrLimit.Error() || page.Hosts[3].AvailableCapabilities != 0 {
		t.Fatalf("unexpected native inventory: %+v", page)
	}
	encoded, err := json.Marshal(page)
	if err != nil {
		t.Fatal(err)
	}
	var want, got any
	if json.Unmarshal(data, &want) != nil || json.Unmarshal(encoded, &got) != nil || !reflect.DeepEqual(want, got) {
		t.Fatalf("native response no longer matches client fixture: %s", encoded)
	}
}

func TestHostWireFields(t *testing.T) {
	common := []string{"id", "name", "capabilities", "status", "require_consent", "desktop_scope"}
	for _, tc := range []struct {
		host  any
		extra []string
	}{
		{NativeHost{}, []string{"available_capabilities", "connect_error"}},
		{HostSummary{}, []string{"revision", "platform", "last_seen"}},
	} {
		data, err := json.Marshal(tc.host)
		if err != nil {
			t.Fatal(err)
		}
		var fields map[string]json.RawMessage
		if err := json.Unmarshal(data, &fields); err != nil {
			t.Fatal(err)
		}
		want := slices.Concat(common, tc.extra)
		for _, key := range want {
			if _, ok := fields[key]; !ok {
				t.Errorf("%T missing %s", tc.host, key)
			}
		}
		if len(fields) != len(want) || string(fields["require_consent"]) != "false" {
			t.Errorf("unexpected %T response: %s", tc.host, data)
		}
	}
}

func TestInventoryUsesServerStateAndEffectiveGrants(t *testing.T) {
	cases := []struct {
		name, status string
		caps         uint32
		change       func(*fixture, *model.State)
	}{
		{"ready", "ready", 3, func(f *fixture, s *model.State) {}},
		{"stale heartbeat", "offline", 3, func(f *fixture, s *model.State) {
			h := s.Hosts["host"]
			h.LastSeen = f.now.Add(-HeartbeatTimeout)
			s.Hosts[h.ID] = h
		}},
		{"future heartbeat", "offline", 3, func(f *fixture, s *model.State) {
			h := s.Hosts["host"]
			h.LastSeen = f.now.Add(time.Hour)
			s.Hosts[h.ID] = h
		}},
		{"disabled", "disabled", 3, func(f *fixture, s *model.State) { h := s.Hosts["host"]; h.Enabled = false; s.Hosts[h.ID] = h }},
		{"VPN expired", "vpn_offline", 3, func(f *fixture, s *model.State) { l := s.Leases["lh"]; l.ExpiresAt = f.now; s.Leases[l.ID] = l }},
		{"owner disabled", "vpn_offline", 3, func(f *fixture, s *model.State) { u := s.Users["owner"]; u.Disabled = true; s.Users[u.ID] = u }},
		{"grant expired", "ready", 0, func(f *fixture, s *model.State) {
			for id, g := range s.RemoteGrants {
				g.ExpiresAt = f.now
				s.RemoteGrants[id] = g
			}
		}},
		{"admin without grant", "ready", 0, func(f *fixture, s *model.State) { clear(s.RemoteGrants) }},
		{"host capabilities reduced", "ready", 1, func(f *fixture, s *model.State) { h := s.Hosts["host"]; h.Capabilities = 1; s.Hosts[h.ID] = h }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := setup(t)
			if err := f.m.Store.Update(func(s *model.State) error { tc.change(f, s); return nil }); err != nil {
				t.Fatal(err)
			}
			got, err := f.m.List(context.Background(), f.c, "")
			if err != nil || len(got.Hosts) != 1 {
				t.Fatalf("inventory: %+v %v", got, err)
			}
			h := got.Hosts[0]
			if h.Status != tc.status || h.AvailableCapabilities != tc.caps {
				t.Fatalf("summary: %+v", h)
			}
		})
	}
}

func TestInventoryBusyAndRevocation(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	got, err := f.m.List(context.Background(), f.c, "")
	if err != nil || got.Hosts[0].Status != "busy" {
		t.Fatalf("busy: %+v %v", got, err)
	}
	if _, err = f.m.Acquire(context.Background(), f.c, Request{HostID: "host", Generation: 2, Capabilities: 1}, "another-operation-key"); !errors.Is(err, ErrBusy) {
		t.Fatalf("busy acquisition: %v", err)
	}
	if err = f.m.Revoke(context.Background(), f.c, a.Session.ID); err != nil {
		t.Fatal(err)
	}
	got, err = f.m.List(context.Background(), f.c, "")
	if err != nil || got.Hosts[0].Status != "ready" {
		t.Fatalf("revoke: %+v %v", got, err)
	}
}

func TestGrantRejectsUnimplementedHostCapabilities(t *testing.T) {
	f := setup(t)
	if _, err := f.m.Grant(context.Background(), f.c, model.RemoteGrant{HostID: "host", UserID: "user", Capabilities: 9}); err == nil {
		t.Fatal("clipboard permission accepted for view/input host")
	}
}

func TestAdminInventoryPagesAndSearchPreserveAuthorization(t *testing.T) {
	f := setup(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		original := st.Hosts["host"]
		for i := 0; i < 60; i++ {
			id := fmt.Sprintf("page-%03d", i)
			st.Devices[id] = model.Device{ID: id, UserID: "owner"}
			h := original
			h.ID = id
			h.Name = id
			st.Hosts[id] = h
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	first, err := f.m.AdminList(context.Background(), f.c, "", "")
	if err != nil || len(first.Hosts) != 50 || first.NextAfter == "" {
		t.Fatalf("first page: %d %q %v", len(first.Hosts), first.NextAfter, err)
	}
	second, err := f.m.AdminList(context.Background(), f.c, first.NextAfter, "")
	if err != nil || len(second.Hosts) != 11 || second.NextAfter != "" {
		t.Fatalf("next page: %+v %v", second, err)
	}
	matched, err := f.m.AdminList(context.Background(), f.c, "", "workstation")
	if err != nil || len(matched.Hosts) != 1 || matched.Hosts[0].ID != "host" {
		t.Fatalf("search: %+v %v", matched, err)
	}
	if err := f.m.Store.Update(func(st *model.State) error { delete(st.Credentials, f.c.TokenHash); return nil }); err != nil {
		t.Fatal(err)
	}
	if _, err := f.m.AdminList(context.Background(), f.c, "", ""); !errors.Is(err, model.ErrUnauthorized) {
		t.Fatalf("revoked credential accepted: %v", err)
	}
}

func TestRemoteSweepLoadsOnlySessionDependencies(t *testing.T) {
	f := setup(t)
	f.acquire(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		st.Users["idle"] = model.User{ID: "idle"}
		st.Devices["idle"] = model.Device{ID: "idle", UserID: "idle"}
		st.Credentials["idle"] = model.Credential{UserID: "idle", DeviceID: "idle"}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	f.now = f.now.Add(LeaseDuration + time.Second)
	if err := f.m.Store.RemoteSweep(context.Background(), f.now, func(st *model.State) error {
		if _, ok := st.Users["idle"]; ok {
			t.Fatal("idle account loaded into sweep")
		}
		if len(st.Devices) != 2 || len(st.Credentials) != 1 || len(st.Leases) != 2 {
			t.Fatal("incomplete session dependency graph")
		}
		f.m.sweep(st, f.now)
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	st, err := f.m.Store.View()
	if err != nil || st.Credentials["idle"].DeviceID != "idle" {
		t.Fatalf("unrelated credential changed: %v", err)
	}
	for _, session := range st.RemoteSessions {
		if session.State != "closed" {
			t.Fatal("expired session not closed")
		}
	}
}

func TestNativeInventoryPagesAreBoundedAndKeepGeneration(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		original := st.Hosts["host"]
		for i := 0; i < 61; i++ {
			id := fmt.Sprintf("native-%03d", i)
			h := original
			h.ID = id
			st.Hosts[id] = h
			st.Devices[id] = model.Device{ID: id, UserID: "owner"}
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	seen := map[string]bool{}
	after := ""
	for {
		page, err := f.m.List(context.Background(), f.c, after)
		if err != nil {
			t.Fatal(err)
		}
		if len(page.Hosts) > 50 || page.NextGeneration != a.Session.Generation+1 {
			t.Fatalf("unbounded or incomplete native page: %+v", page)
		}
		for _, h := range page.Hosts {
			if seen[h.ID] {
				t.Fatalf("duplicate host %s", h.ID)
			}
			seen[h.ID] = true
		}
		if page.NextAfter == "" {
			break
		}
		if page.NextAfter <= after {
			t.Fatal("cursor did not advance")
		}
		after = page.NextAfter
	}
	if len(seen) != 62 {
		t.Fatalf("missing hosts: %d", len(seen))
	}
	target, err := f.m.Lookup(context.Background(), f.c, "native-060")
	if err != nil || len(target.Hosts) != 1 || target.Hosts[0].ID != "native-060" || target.NextGeneration != a.Session.Generation+1 || target.NextAfter != "" {
		t.Fatal("target lookup lost generation or loaded unrelated hosts", target, err)
	}
	if err := f.m.Store.Update(func(st *model.State) error {
		u := st.Users[f.c.UserID]
		u.Role = "user"
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	page, err := f.m.List(context.Background(), f.c, "")
	if err != nil || len(page.Hosts) != 1 || page.Hosts[0].ID != "host" {
		t.Fatalf("ungranted hosts leaked: %+v %v", page, err)
	}
	target, err = f.m.Lookup(context.Background(), f.c, "native-060")
	if err != nil || len(target.Hosts) != 0 {
		t.Fatal("ungranted target leaked", target, err)
	}
	target, err = f.m.Lookup(context.Background(), f.c, "host")
	if err != nil || len(target.Hosts) != 1 || target.Hosts[0].AvailableCapabilities != 3 {
		t.Fatal("granted target unavailable", target, err)
	}
	if err := f.m.Store.Update(func(st *model.State) error { delete(st.Credentials, f.c.TokenHash); return nil }); err != nil {
		t.Fatal(err)
	}
	if _, err := f.m.Lookup(context.Background(), f.c, "host"); !errors.Is(err, model.ErrUnauthorized) {
		t.Fatal("revoked credential accepted", err)
	}
}
