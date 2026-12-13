package store

import (
	"context"
	"fmt"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestAdminSummaryAndPages(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	now := time.Now().UTC()
	if err = s.Update(func(st *model.State) error {
		for i := 0; i < 55; i++ {
			id := fmt.Sprintf("%03d", i)
			st.Users[id] = model.User{ID: id}
			st.Devices[id] = model.Device{ID: id, UserID: id}
			st.Leases[id] = model.Lease{ID: id, UserID: id, DeviceID: id, ExpiresAt: now.Add(time.Minute)}
		}
		st.Resources["lan"] = model.Resource{ID: "lan", Protocol: "tcp"}
		st.Resources["exit"] = model.Resource{ID: "exit", Protocol: "internet"}
		u := st.Users["000"]
		u.Disabled = true
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	st, counts, err := s.AdminSummary(context.Background(), now)
	if err != nil || len(st.Users) != 0 || counts["leases"] != 54 || counts["users"] != 55 || counts["resources"] != 1 {
		t.Fatal(counts, err)
	}
	page, next, err := s.AdminPage(context.Background(), "users", "")
	if err != nil || len(page.Users) != 50 || next != "049" || len(page.Resources) != 0 {
		t.Fatal(next, err)
	}
	page, next, err = s.AdminPage(context.Background(), "users", next)
	if err != nil || len(page.Users) != 5 || next != "" {
		t.Fatal(next, err)
	}
	first, err := s.AdminSessions(t.Context(), "", now)
	if err != nil || len(first.Sessions) != 50 || first.NextAfter != "050" || first.Sessions[0].Owner != "001" {
		t.Fatal(first, err)
	}
	last, err := s.AdminSessions(t.Context(), first.NextAfter, now)
	if err != nil || len(last.Sessions) != 4 || last.Sessions[0].ID != "051" || last.NextAfter != "" {
		t.Fatal(last, err)
	}
}

func TestSessionPagesAreIndependentOfIdleDevices(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if err = s.Update(func(st *model.State) error {
		st.Users["u"] = model.User{ID: "u", Alias: "owner"}
		st.Devices["browser"] = model.Device{ID: "browser", UserID: "u", ClientType: "admin"}
		for i := 0; i < 51; i++ {
			id := fmt.Sprintf("d%03d", i)
			st.Devices[id] = model.Device{ID: id, UserID: "u"}
		}
		st.Leases["last"] = model.Lease{ID: "last", UserID: "u", DeviceID: "d050", ExpiresAt: time.Now().Add(time.Hour)}
		st.Leases["expired"] = model.Lease{ID: "expired", UserID: "u", DeviceID: "d000", ExpiresAt: time.Now().Add(-time.Hour)}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	page, err := s.AdminSessions(t.Context(), "", time.Now())
	if err != nil || len(page.Sessions) != 1 || page.Sessions[0].DeviceID != "d050" || page.Sessions[0].Owner != "owner" || page.NextAfter != "" {
		t.Fatal(page, err)
	}
	first, err := s.AdminDevices(t.Context(), "")
	if err != nil || len(first.Devices) != 50 || first.Devices[0].ID != "d000" || first.Devices[0].Owner != "owner" || first.NextAfter != "d049" {
		t.Fatal("device pagination mixed with sessions or web clients", first.NextAfter, err)
	}
	last, err := s.AdminDevices(t.Context(), first.NextAfter)
	if err != nil || len(last.Devices) != 1 || last.Devices[0].ID != "d050" || last.NextAfter != "" {
		t.Fatal("last device missing", err)
	}
}
