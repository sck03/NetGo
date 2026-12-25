package session

import (
	"context"
	"errors"
	"netgo/internal/model"
	"netgo/internal/store"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type signaledPeers struct {
	Peers
	reached chan struct{}
}

func (p signaledPeers) Verify(ctx context.Context, id string) (Binding, error) {
	value, err := p.Peers.Verify(ctx, id)
	close(p.reached)
	return value, err
}

func TestExpiryAfterWriterContention(t *testing.T) {
	for _, acquire := range []bool{false, true} {
		t.Run(map[bool]string{false: "renew", true: "acquire"}[acquire], func(t *testing.T) {
			m, gate, credential, _ := fixture(t)
			state, err := m.Store.View()
			if err != nil {
				t.Fatal(err)
			}
			db, err := store.Open(filepath.Join(t.TempDir(), "sessions.db"))
			if err != nil {
				t.Fatal(err)
			}
			defer db.Close()
			if err := db.Update(func(st *model.State) error { *st = state; return nil }); err != nil {
				t.Fatal(err)
			}
			m.Store = db
			lease, err := m.Acquire(context.Background(), credential, "p1", 1, false, "before")
			if err != nil {
				t.Fatal(err)
			}
			if acquire {
				if err := db.Update(func(st *model.State) error {
					u := st.Users[credential.UserID]
					u.ExpiresAt = lease.ExpiresAt
					st.Users[u.ID] = u
					return nil
				}); err != nil {
					t.Fatal(err)
				}
			}
			locked, release := make(chan struct{}), make(chan struct{})
			var unblock sync.Once
			defer unblock.Do(func() { close(release) })
			done := make(chan error, 1)
			go func() { done <- db.Update(func(*model.State) error { close(locked); <-release; return nil }) }()
			<-locked
			var clock atomic.Value
			clock.Store(lease.ExpiresAt.Add(-time.Millisecond))
			m.Now = func() time.Time { return clock.Load().(time.Time) }
			verified := make(chan struct{})
			m.Peers = signaledPeers{m.Peers, verified}
			result := make(chan error, 1)
			ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
			defer cancel()
			go func() {
				if acquire {
					_, err := m.Acquire(ctx, credential, "p1", 2, false, "after")
					result <- err
				} else {
					_, err := m.Renew(ctx, credential, lease.ID, 1)
					result <- err
				}
			}()
			select {
			case <-verified:
			case <-ctx.Done():
				t.Fatal("peer check timed out")
			}
			// Keep the writer occupied through the boundary. The store-level test
			// separately synchronizes on database/sql's writer wait counter.
			time.Sleep(25 * time.Millisecond)
			clock.Store(lease.ExpiresAt.Add(time.Second))
			unblock.Do(func() { close(release) })
			if err := <-done; err != nil {
				t.Fatal(err)
			}
			if err := <-result; !errors.Is(err, model.ErrForbidden) {
				t.Fatalf("expired authority accepted: %v", err)
			}
			if gate.calls != 1 {
				t.Fatal("rejected request changed gate")
			}
		})
	}
}

type renewalGate struct {
	fakeGate
	renewed int
	failure error
}

func (g *renewalGate) Renew(_ context.Context, lease model.Lease) (bool, error) {
	g.renewed++
	if g.failure != nil {
		return false, g.failure
	}
	g.leases = []model.Lease{lease}
	return true, nil
}
func TestRenewalRejectsInvalidLifetimeBeforeApply(t *testing.T) {
	m, gate, c, _ := fixture(t)
	ctx := context.Background()
	lease, err := m.Acquire(ctx, c, "p1", 1, false, "acquire")
	if err != nil {
		t.Fatal(err)
	}
	for _, ttl := range []time.Duration{0, 121 * time.Second} {
		m.TTL = ttl
		if _, err = m.Renew(ctx, c, lease.ID, 1); err == nil || gate.calls != 1 {
			t.Fatal("invalid TTL reached gateway", ttl, err)
		}
	}
	stored, err := m.Store.Lease(ctx, lease.ID)
	if err != nil || !stored.Equal(lease) {
		t.Fatal("invalid renewal changed lease", err)
	}
}

func TestRenewalDeltaAndFailureFence(t *testing.T) {
	m, _, credential, _ := fixture(t)
	g := &renewalGate{}
	m.Gate = g
	ctx := context.Background()
	lease, err := m.Acquire(ctx, credential, "p1", 1, false, "acquire")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = m.Renew(ctx, credential, lease.ID, 1); err != nil {
		t.Fatal(err)
	}
	if g.calls != 1 || g.renewed != 1 {
		t.Fatal("unchanged renewal rebuilt policy", g.calls, g.renewed)
	}
	g.failure = errors.New("helper unavailable")
	if _, err = m.Renew(ctx, credential, lease.ID, 1); err == nil {
		t.Fatal("failed delta accepted")
	}
	state, err := m.Store.View()
	if err != nil || len(state.Leases) != 0 || len(g.leases) != 0 {
		t.Fatal("failure did not close access", err)
	}
}
