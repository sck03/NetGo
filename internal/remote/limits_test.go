package remote

import (
	"errors"
	"netgo/internal/model"
	"testing"
)

func TestRemoteLimitIndependentOfVPNLimit(t *testing.T) {
	for _, limit := range []int{0, 1} {
		t.Run(string(rune('0'+limit)), func(t *testing.T) {
			f := setup(t)
			if err := f.m.Store.Update(func(st *model.State) error {
				u := st.Users[f.c.UserID]
				u.MaxSessions = 100
				u.MaxRemoteSessions = limit
				st.Users[u.ID] = u
				return nil
			}); err != nil {
				t.Fatal(err)
			}
			_, err := f.m.Acquire(t.Context(), f.c, Request{HostID: "host", Generation: 1, Capabilities: 1}, "remote-limit-independent")
			if limit == 0 && !errors.Is(err, model.ErrConflict) {
				t.Fatalf("remote disabled but VPN capacity allowed acquisition: %v", err)
			}
			if limit == 1 && err != nil {
				t.Fatal(err)
			}
		})
	}
}

func TestInventoryDescribesDesktopScope(t *testing.T) {
	f := setup(t)
	page, err := f.m.List(t.Context(), f.c, "")
	if err != nil || len(page.Hosts) != 1 {
		t.Fatal(page, err)
	}
	if page.Hosts[0].DesktopScope != "user_session" {
		t.Fatal("missing desktop prerequisites")
	}
}
