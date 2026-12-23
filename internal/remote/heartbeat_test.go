package remote

import (
	"errors"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestIdleHeartbeatNeverRevivesAnUnreportedSession(t *testing.T) {
	for _, id := range []string{"", "other"} {
		f := setup(t)
		a := f.acquire(t)
		f.now = f.now.Add(HeartbeatTimeout)
		for _, reported := range []string{id, a.Session.ID} {
			result, err := f.m.Heartbeat(t.Context(), f.h, f.boot, reported)
			if err != nil || result.Authorization != nil {
				t.Fatal("unreported session revived", reported, err)
			}
		}
		st, err := f.m.Store.View()
		if err != nil || st.RemoteSessions[a.Session.ID].State != "closed" {
			t.Fatal("stale session retained", err)
		}
	}
}

func TestIdleHeartbeatValidatesEvenWhenSkippingDuplicateWrites(t *testing.T) {
	f := setup(t)
	start := f.now
	for _, elapsed := range []time.Duration{time.Millisecond, 3 * time.Second} {
		f.now = start.Add(elapsed)
		if _, err := f.m.Heartbeat(t.Context(), f.h, "wrong", ""); !errors.Is(err, ErrUnavailable) {
			t.Fatal(err)
		}
		if _, err := f.m.Heartbeat(t.Context(), f.h, f.boot, ""); err != nil {
			t.Fatal(err)
		}
		st, err := f.m.Store.View()
		want := f.now
		if elapsed < time.Second {
			want = start
		}
		if err != nil || !st.Hosts[f.h.DeviceID].LastSeen.Equal(want) {
			t.Fatal("unexpected idle write", st.Hosts[f.h.DeviceID].LastSeen, err)
		}
	}
}

func TestHeartbeatReturnsOnlyCurrentHostAuthorization(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	if _, err := f.m.Consume(t.Context(), f.h, a.Session.ID, 1, f.boot, proof(t, a, f.controller)); err != nil {
		t.Fatal(err)
	}
	f.now = f.now.Add(time.Second)
	result, err := f.m.Heartbeat(t.Context(), f.h, f.boot, a.Session.ID)
	if err != nil || result.Authorization == nil {
		t.Fatal(result, err)
	}
	if result.Authorization.Session.ControllerAuth != "" || result.Authorization.Session.State != "active" {
		t.Fatal("invalid public authorization")
	}
	if _, err = f.m.Heartbeat(t.Context(), f.c, f.boot, a.Session.ID); !errors.Is(err, ErrUnavailable) {
		t.Fatal("controller impersonated host", err)
	}
	if _, err = f.m.Heartbeat(t.Context(), f.h, "old-boot", a.Session.ID); !errors.Is(err, ErrUnavailable) {
		t.Fatal("old boot accepted", err)
	}
	if err = f.m.Revoke(t.Context(), f.c, a.Session.ID); err != nil {
		t.Fatal(err)
	}
	result, err = f.m.Heartbeat(t.Context(), f.h, f.boot, a.Session.ID)
	if err != nil || result.Authorization != nil {
		t.Fatal("revoked session returned a ticket", err)
	}
	result, err = f.m.Heartbeat(t.Context(), f.h, f.boot, "missing")
	if err != nil || result.Authorization != nil {
		t.Fatal("missing session stopped healthy host", err)
	}
}

func TestHeartbeatDoesNotResurrectStaleSessionOrCredential(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	f.now = f.now.Add(HeartbeatTimeout)
	result, err := f.m.Heartbeat(t.Context(), f.h, f.boot, a.Session.ID)
	if err != nil || result.Authorization != nil {
		t.Fatal("stale host session revived", err)
	}
	result, err = f.m.Heartbeat(t.Context(), f.h, f.boot, a.Session.ID)
	if err != nil || result.Authorization != nil {
		t.Fatal("fresh heartbeat resurrected retired session", err)
	}
	if err = f.m.Store.Update(func(st *model.State) error { delete(st.Credentials, f.h.TokenHash); return nil }); err != nil {
		t.Fatal(err)
	}
	if _, err = f.m.Heartbeat(t.Context(), f.h, f.boot, ""); !errors.Is(err, model.ErrUnauthorized) {
		t.Fatal("revoked host credential accepted", err)
	}
}
