package remote

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestInventoryExcludesHistoryAndHistoryIsBounded(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		for i := 0; i < 2500; i++ {
			r := a.Session
			r.ID = fmt.Sprintf("closed-session-%08d", i)
			r.Generation = uint64(i + 2)
			r.Close(f.now, "host_closed")
			r.ControllerAuth = "secret"
			st.RemoteSessions[r.ID] = r
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	inv, err := f.m.List(context.Background(), f.c, "")
	if err != nil {
		t.Fatal(err)
	}
	b, _ := json.Marshal(inv)
	var payload map[string]json.RawMessage
	_ = json.Unmarshal(b, &payload)
	if payload["grants"] != nil || payload["sessions"] != nil {
		t.Fatal("unused native response fields", string(b))
	}
	if len(b) > 1<<20 || inv.NextGeneration != 2502 {
		t.Fatal("history polluted inventory", len(b), inv.NextGeneration)
	}
	page, err := f.m.Store.RemoteHistory(context.Background(), "", 50, f.now)
	if err != nil || len(page.Sessions) != 50 || page.NextBefore == "" {
		t.Fatal(page, err)
	}
	admin, err := f.m.AdminList(context.Background(), f.c, "", "")
	if err != nil || len(admin.Sessions) != 1 {
		t.Fatal(admin, err)
	}
	wire, err := json.Marshal([]any{admin, inv, page})
	if err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"controller_auth", "binding", "controller_lease", "host_lease", "host_boot", "transport_key", "secret"} {
		if bytes.Contains(wire, []byte(key)) {
			t.Fatal("unexpected inventory/history field", key)
		}
	}
	next, err := f.m.Store.RemoteHistory(context.Background(), page.NextBefore, 50, f.now)
	if err != nil || len(next.Sessions) != 50 || next.Sessions[0].ID >= page.Sessions[len(page.Sessions)-1].ID {
		t.Fatal("cursor repeated history", err)
	}
}

func TestDisconnectIsIdempotentAcrossPeers(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	inv, err := f.m.AdminList(t.Context(), f.c, "", "")
	if err != nil || len(inv.Sessions) != 1 || inv.Sessions[0].ControllerID != f.c.DeviceID {
		t.Fatal("missing controller", inv, err)
	}
	first := f.now
	for _, peer := range []model.Credential{f.h, f.c, f.h} {
		if err := f.m.Revoke(t.Context(), peer, a.Session.ID); err != nil {
			t.Fatal(err)
		}
		f.now = f.now.Add(time.Second)
	}
	history, err := f.m.Store.RemoteHistory(t.Context(), "", 10, f.now)
	if err != nil || len(history.Sessions) != 1 {
		t.Fatal(history, err)
	}
	s := history.Sessions[0]
	if s.ControllerID != f.c.DeviceID || !s.ClosedAt.Equal(first) || s.CloseReason != "host_closed" {
		t.Fatal(s)
	}
	audit, err := f.m.Store.Audit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, e := range audit.Events {
		if e.Object == a.Session.ID && e.Action == "remote.session.revoke" {
			n++
		}
	}
	if n != 1 {
		t.Fatalf("got %d disconnect records", n)
	}
}

func TestHistoryUsesCreationTimeAndRetainsItAcrossRenewal(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	f.now = f.now.Add(time.Second)
	activation := f.now
	if _, err := f.m.Consume(context.Background(), f.h, a.Session.ID, a.Session.Sequence, f.boot, proof(t, a, f.controller)); err != nil {
		t.Fatal(err)
	}
	f.now = f.now.Add(time.Second)
	renewed, err := f.m.Renew(context.Background(), f.c, a.Session.ID, 1)
	if err != nil || !renewed.Session.ActivatedAt.Equal(activation) || !renewed.Session.CreatedAt.Equal(a.Session.CreatedAt) || !renewed.Session.IssuedAt.After(a.Session.IssuedAt) {
		t.Fatal("renew changed start time", err)
	}
	if err = f.m.Revoke(context.Background(), f.c, a.Session.ID); err != nil {
		t.Fatal(err)
	}
	if err = f.m.Store.Update(func(st *model.State) error {
		for i, id := range []string{"z-oldest", "a-newest", "m-middle"} {
			r := a.Session
			r.ID = id
			r.State = "closed"
			r.CreatedAt = f.now.Add(time.Duration([]int{-3, -1, -2}[i]) * time.Hour)
			r.ClosedAt = f.now
			st.RemoteSessions[id] = r
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	first, err := f.m.Store.RemoteHistory(context.Background(), "", 2, f.now)
	if err != nil || len(first.Sessions) != 2 || first.Sessions[0].ID != a.Session.ID || first.Sessions[1].ID != "a-newest" {
		t.Fatal("history not chronological", first, err)
	}
	if !first.Sessions[0].ActivatedAt.Equal(activation) || !first.Sessions[1].ActivatedAt.IsZero() {
		t.Fatal("history lost activation or counted an unconsumed ticket", first.Sessions)
	}
	if err = f.m.Store.Update(func(st *model.State) error { delete(st.RemoteSessions, "a-newest"); return nil }); err != nil {
		t.Fatal(err)
	}
	next, err := f.m.Store.RemoteHistory(context.Background(), first.NextBefore, 2, f.now)
	if err != nil || len(next.Sessions) != 2 || next.Sessions[0].ID != "m-middle" || next.Sessions[1].ID != "z-oldest" {
		t.Fatal("cursor depended on retained row", next, err)
	}
	if _, err = f.m.Store.RemoteHistory(context.Background(), "invalid!", 2, f.now); err == nil {
		t.Fatal("invalid cursor accepted")
	}
}
