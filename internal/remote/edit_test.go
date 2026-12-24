package remote

import (
	"context"
	"errors"
	"netgo/internal/model"
	"testing"
	"time"
)

func BenchmarkIdleHostHeartbeat(b *testing.B) {
	benchmarkHostHeartbeat(b, time.Microsecond)
}

func BenchmarkPeriodicHostHeartbeat(b *testing.B) {
	benchmarkHostHeartbeat(b, 3*time.Second)
}

func BenchmarkScheduledIdleHostHeartbeat(b *testing.B) {
	benchmarkHostHeartbeat(b, 5*time.Second)
}

func benchmarkHostHeartbeat(b *testing.B, interval time.Duration) {
	f := setup(b)
	// Advance the fixture clock, not wall time. Neither credential nor VPN
	// renewal is part of the operation under measurement.
	f.h.ExpiresAt = f.now.AddDate(10, 0, 0)
	if err := f.m.Store.Update(func(st *model.State) error {
		st.Credentials[f.h.TokenHash] = f.h
		lease := st.Leases["lh"]
		lease.ExpiresAt = f.h.ExpiresAt
		st.Leases[lease.ID] = lease
		return nil
	}); err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for b.Loop() {
		f.now = f.now.Add(interval)
		if _, err := f.m.Heartbeat(b.Context(), f.h, f.boot, ""); err != nil {
			b.Fatal(err)
		}
	}
}

func TestGrantPreservesUnavailablePermissionsWithoutAddingNewOnes(t *testing.T) {
	f := setup(t)
	ctx := context.Background()
	st, err := f.m.Store.View()
	if err != nil {
		t.Fatal(err)
	}
	h := st.Hosts["host"]
	h.Capabilities = 1
	if _, err := f.m.Register(ctx, f.h, h); err != nil {
		t.Fatal(err)
	}
	g := st.RemoteGrants[model.Hash("user:host")]
	g.ExpiresAt = f.now.Add(time.Hour)
	saved, err := f.m.Grant(ctx, f.c, g)
	if err != nil || saved.Capabilities != 3 {
		t.Fatal(saved, err)
	}
	g = saved.RemoteGrant
	g.Capabilities = 1
	saved, err = f.m.Grant(ctx, f.c, g)
	if err != nil {
		t.Fatal(err)
	}
	g = saved.RemoteGrant
	g.Capabilities = 3
	if _, err = f.m.Grant(ctx, f.c, g); err == nil || err.Error() != "remote_capabilities_unavailable" {
		t.Fatal(err)
	}
}

func TestGrantEditsFenceStaleFormsAndRecreation(t *testing.T) {
	f := setup(t)
	ctx := context.Background()
	a := f.acquire(t)
	st, _ := f.m.Store.View()
	original := st.RemoteGrants[a.Session.GrantID]
	restricted := original
	restricted.Capabilities = 1
	saved, err := f.m.Grant(ctx, f.c, restricted)
	if err != nil || saved.EditToken == original.EditToken {
		t.Fatal(saved, err)
	}
	if !saved.Active {
		t.Fatal("permanent grant lost authoritative active status")
	}
	if _, err = f.m.Grant(ctx, f.c, original); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("stale grant accepted", err)
	}
	st, _ = f.m.Store.View()
	if st.RemoteGrants[original.ID].Capabilities != 1 || st.RemoteSessions[a.Session.ID].State != "closed" {
		t.Fatal("old access restored")
	}
	if err = f.m.DeleteGrant(ctx, f.c, original.ID, original.EditToken); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("stale delete", err)
	}
	if err = f.m.DeleteGrant(ctx, f.c, original.ID, saved.EditToken); err != nil {
		t.Fatal(err)
	}
	if _, err = f.m.Grant(ctx, f.c, saved.RemoteGrant); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("deleted grant restored", err)
	}
	restricted.EditToken = ""
	recreated, err := f.m.Grant(ctx, f.c, restricted)
	if err != nil || recreated.EditToken == original.EditToken {
		t.Fatal(recreated, err)
	}
	if _, err = f.m.Grant(ctx, f.c, original); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("old incarnation accepted", err)
	}
	if err = f.m.DeleteGrant(ctx, f.c, original.ID, saved.EditToken); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("recreated grant removed", err)
	}
}
