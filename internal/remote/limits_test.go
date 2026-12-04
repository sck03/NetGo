package remote

import (
	"errors"
	"netgo/internal/model"
	"testing"
	"time"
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
			if limit == 0 && !errors.Is(err, ErrDisabled) {
				t.Fatalf("remote disabled but VPN capacity allowed acquisition: %v", err)
			}
			if limit == 1 && err != nil {
				t.Fatal(err)
			}
			page, err := f.m.List(t.Context(), f.c, "")
			if err != nil || len(page.Hosts) != 1 {
				t.Fatal(page, err)
			}
			want := ErrLimit.Error()
			if limit == 0 {
				want = ErrDisabled.Error()
			}
			if page.Hosts[0].ConnectError != want {
				t.Fatalf("quota advice = %q, want %q", page.Hosts[0].ConnectError, want)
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

func TestInventoryQuotaIncludesSessionsOutsideSelectedHost(t *testing.T) {
	f := setup(t)
	if err := f.m.Store.Update(func(st *model.State) error {
		u := st.Users[f.c.UserID]
		u.MaxRemoteSessions = 1
		st.Users[u.ID] = u
		h := st.Hosts["host"]
		h.ID, h.Name = "other", "Other desktop"
		st.Hosts[h.ID] = h
		d := st.Devices["host"]
		d.ID = h.ID
		st.Devices[d.ID] = d
		l := st.Leases["lh"]
		l.ID, l.DeviceID = "other-lease", h.ID
		st.Leases[l.ID] = l
		g := st.RemoteGrants[model.Hash(f.c.UserID+":host")]
		g.ID, g.HostID = model.Hash(f.c.UserID+":other"), h.ID
		st.RemoteGrants[g.ID] = g
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	f.acquire(t)
	page, err := f.m.Lookup(t.Context(), f.c, "other")
	if err != nil || len(page.Hosts) != 1 || page.Hosts[0].ConnectError != ErrLimit.Error() {
		t.Fatal("missing cross-host quota advice", page, err)
	}
	// Advisory quota recovers when the other session expires, without requiring
	// that host to appear on the selected page or a persisted cleanup first.
	f.now = f.now.Add(LeaseDuration + time.Millisecond)
	page, err = f.m.Lookup(t.Context(), f.c, "other")
	if err != nil || len(page.Hosts) != 1 || page.Hosts[0].ConnectError != "" {
		t.Fatal("expired session retained quota", page, err)
	}
}
