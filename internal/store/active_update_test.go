package store

import (
	"context"
	"errors"
	"fmt"
	"netgo/internal/model"
	"reflect"
	"testing"
	"time"
)

func TestScopedEditsKeepGateAndRemoteOwners(t *testing.T) {
	s, c := renewalFixture(t)
	before, err := s.View()
	if err != nil {
		t.Fatal(err)
	}
	err = s.VPNResourceUpdate(t.Context(), c, "2", ResourceEdit, func(st *model.State) error {
		if len(st.Users) != 2 || len(st.Resources) != 1 || len(st.Leases) != 2 || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("edit loaded offline owners or omitted live dependencies")
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	err = s.VPNResourceUpdate(t.Context(), c, "2", ResourceDelete, func(st *model.State) error {
		if len(st.Users) != 3 || len(st.Resources) != 1 || len(st.Leases) != 2 || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("resource scope omitted an owner or loaded inactive rows")
		}
		delete(st.Resources, "2")
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	err = s.VPNUserEdit(t.Context(), c, "0", []string{"3"}, func(st *model.State) error {
		if len(st.Credentials) != 1 || len(st.Resources) != 1 || len(st.Leases) != 2 || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("account scope omitted authority or loaded inactive rows")
		}
		return st.InvalidateUser("0")
	})
	if err != nil {
		t.Fatal(err)
	}
	after, err := s.View()
	if err != nil || len(after.Users["2"].Resources) != 0 || after.Users["2"].EditRevision != before.Users["2"].EditRevision+1 || len(after.Credentials) != 199 || len(model.RemoteRoutes(after)) != 0 || after.Revision != before.Revision+2 {
		t.Fatal("ownership or policy revision lost", err)
	}
}

func TestVPNSweepLoadsOnlyDueRowsAndActiveGraph(t *testing.T) {
	s, _ := renewalFixture(t)
	if err := s.VPNSweep(t.Context(), time.Now(), func(st *model.State) error {
		if len(st.Users) != 2 || len(st.Devices) != 2 || len(st.Credentials) != 1 || len(st.Resources) != 0 || len(st.Operations) != 0 || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("sweep loaded unrelated history or lost active dependencies")
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
}

func TestActiveUpdatesPreserveHistoryAndInvalidateRoutes(t *testing.T) {
	for _, policy := range []bool{false, true} {
		t.Run(fmt.Sprint(policy), func(t *testing.T) {
			s, c := renewalFixture(t)
			err := s.Update(func(st *model.State) error {
				for i := 0; i < 100; i++ {
					r := st.RemoteSessions["remote"]
					r.ID = fmt.Sprintf("history-%d", i)
					r.Close(time.Now(), "host_closed")
					st.RemoteSessions[r.ID] = r
				}
				st.RemoteOperations["keep"] = model.RemoteOperation{SessionID: "history-0"}
				return nil
			})
			if err != nil {
				t.Fatal(err)
			}
			before, _ := s.View()
			write := func(fn func(*model.State) error) error { return s.VPNUpdate(context.Background(), fn) }
			if policy {
				write = func(fn func(*model.State) error) error {
					return s.RemoteGrantUpdate(context.Background(), c, model.RemoteGrant{ID: "g"}, fn)
				}
			}
			mutation := func(st *model.State) error {
				if len(st.RemoteSessions) != 1 || len(st.RemoteOperations) != 0 {
					t.Fatal("retained history loaded on active path")
				}
				if policy && (len(st.Users) != 2 || len(st.Devices) != 2 || len(st.RemoteGrants) != 1) {
					t.Fatal("unrelated policy dependencies loaded")
				}
				if len(model.RemoteRoutes(*st)) != 1 {
					t.Fatal("active route dependency missing")
				}
				if policy {
					delete(st.RemoteGrants, "g")
					r := st.RemoteSessions["remote"]
					r.Close(time.Now(), "host_closed")
					st.RemoteSessions[r.ID] = r
				} else {
					delete(st.Leases, "0")
				}
				return nil
			}
			failure := errors.New("rollback")
			if err := write(func(st *model.State) error { mutation(st); return failure }); !errors.Is(err, failure) {
				t.Fatal(err)
			}
			after, _ := s.View()
			if !reflect.DeepEqual(before, after) {
				t.Fatal("failed scoped update committed")
			}
			if err := write(mutation); err != nil {
				t.Fatal(err)
			}
			after, _ = s.View()
			if after.Revision != before.Revision+1 || len(model.RemoteRoutes(after)) != 0 {
				t.Fatal("route revision not invalidated")
			}
			if len(after.RemoteSessions) != len(before.RemoteSessions) || !reflect.DeepEqual(before.RemoteOperations, after.RemoteOperations) {
				t.Fatal("history/idempotency lost")
			}
			for id, r := range before.RemoteSessions {
				if r.State == "closed" && !reflect.DeepEqual(r, after.RemoteSessions[id]) {
					t.Fatal("closed history mutated")
				}
			}
		})
	}
}

func TestVPNMutationScopesPreserveUnrelatedReplayKeys(t *testing.T) {
	s, c := renewalFixture(t)
	if err := s.Update(func(st *model.State) error {
		// Gateway admission must retain unrelated active lease owners even when
		// they do not participate in any remote session.
		st.Leases["199"] = model.Lease{ID: "199", UserID: "199", DeviceID: "199", ExpiresAt: time.Now().Add(time.Minute)}
		st.Credentials["route-auth"] = st.Credentials["0"]
		remote := st.RemoteSessions["remote"]
		remote.ControllerAuth = "route-auth"
		st.RemoteSessions["remote"] = remote
		for _, key := range []string{"selected", "unrelated"} {
			st.Operations[key] = model.Operation{Fingerprint: key, ExpiresAt: time.Now().Add(time.Minute)}
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	before, _ := s.View()
	if err := s.VPNAdmission(context.Background(), c, "selected", func(st *model.State) error {
		if len(st.Users) != 3 || st.Users["199"].ID != "199" || len(st.Devices) != 2 || len(st.Resources) != 1 || len(st.Leases) != 3 {
			t.Fatal("admission loaded inactive identities or lost gateway dependencies")
		}
		if len(st.Credentials) != 2 || st.Credentials[c.TokenHash].UserID != c.UserID || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("admission loaded unrelated credentials or lost caller")
		}
		if len(st.Operations) != 1 || st.Operations["selected"].Fingerprint != "selected" {
			t.Fatal("admission loaded unrelated keys")
		}
		st.Operations["selected"] = model.Operation{Fingerprint: "saved"}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.VPNAccessUpdate(context.Background(), func(st *model.State) error {
		if len(st.Operations) != 0 || len(model.RemoteRoutes(*st)) != 1 {
			t.Fatal("incorrect access dependencies")
		}
		delete(st.Leases, "0")
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	after, err := s.View()
	if !reflect.DeepEqual(before.Credentials, after.Credentials) {
		t.Fatal("admission changed unrelated credentials")
	}
	if err != nil || len(after.Operations) != len(before.Operations) || after.Operations["selected"].Fingerprint != "saved" {
		t.Fatal("scoped mutation lost replay keys", err)
	}
	for key, operation := range before.Operations {
		if key != "selected" && !reflect.DeepEqual(after.Operations[key], operation) {
			t.Fatalf("unrelated replay key changed: %s", key)
		}
	}
	if after.Revision != before.Revision+1 || len(model.RemoteRoutes(after)) != 0 {
		t.Fatal("revocation did not invalidate routes")
	}
}
