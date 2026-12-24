package remote

import (
	"fmt"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestRemoteHistoryHidesExpiredRowsBeforeSweep(t *testing.T) {
	f := setup(t)
	a := f.acquire(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		for _, item := range []struct {
			id       string
			created  time.Time
			closedAt time.Time
		}{
			{"boundary", f.now.Add(-25 * time.Hour), f.now.Add(-24 * time.Hour)},
			{"long-session", f.now.Add(-48 * time.Hour), f.now.Add(-3 * time.Hour)},
			{"recent-history", f.now.Add(-time.Hour), f.now.Add(-time.Hour)},
		} {
			session := a.Session
			session.ID = item.id
			session.State = "closed"
			session.CreatedAt = item.created
			session.ClosedAt = item.closedAt
			st.RemoteSessions[item.id] = session
		}
		for i := 0; i < 260; i++ {
			r := a.Session
			r.ID = fmt.Sprintf("expired-%03d", i)
			r.CreatedAt = f.now.Add(-26 * time.Hour)
			r.Close(f.now.Add(-25 * time.Hour), "host_closed")
			st.RemoteSessions[r.ID] = r
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	page, err := f.m.Store.RemoteHistory(t.Context(), "", 2, f.now)
	if err != nil || len(page.Sessions) != 2 || page.Sessions[0].ID != "recent-history" || page.Sessions[1].ID != "boundary" || page.NextBefore == "" {
		t.Fatalf("expired history visible before cleanup sweep: %+v, %v", page.Sessions, err)
	}
	f.now = f.now.Add(time.Second)
	if err = f.m.Sweep(t.Context()); err != nil {
		t.Fatal(err)
	}
	next, err := f.m.Store.RemoteHistory(t.Context(), page.NextBefore, 10, f.now)
	if err != nil || len(next.Sessions) != 1 || next.Sessions[0].ID != "long-session" || next.NextBefore != "" {
		t.Fatal(next, err)
	}
}
