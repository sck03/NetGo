package accounts

import (
	"errors"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"netgo/internal/store"
	"testing"
	"time"
)

func TestMetadataEditRechecksAdminAndEditRevision(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	u := model.User{ID: "admin", Alias: "admin", Email: "admin@example.test", Role: "admin", MaxDevices: 1, MaxSessions: 1, MaxRemoteSessions: 1}
	c := model.Credential{TokenHash: "token", UserID: u.ID, DeviceID: "device", ExpiresAt: time.Now().Add(time.Hour)}
	if err := db.Update(func(st *model.State) error {
		st.Users[u.ID] = u
		st.Devices[c.DeviceID] = model.Device{ID: c.DeviceID, UserID: u.ID}
		st.Credentials[c.TokenHash] = c
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	s := Service{Store: db} // Display edits need no VPN manager or upstream IO.
	ctx := authorization.WithAdmin(t.Context(), c)
	u.Name = "New name"
	saved, err := s.Update(ctx, u.ID, Editable(u))
	if err != nil || saved.EditRevision != 1 || saved.AuthRevision != 0 {
		t.Fatal(saved, err)
	}
	if _, err := s.Update(ctx, u.ID, Editable(u)); !errors.Is(err, model.ErrEditConflict) {
		t.Fatal("stale editor accepted", err)
	}
	if err := db.Update(func(st *model.State) error { delete(st.Credentials, c.TokenHash); return nil }); err != nil {
		t.Fatal(err)
	}
	saved.Name = "Rejected"
	if _, err := s.Update(ctx, saved.ID, Editable(saved)); !errors.Is(err, model.ErrUnauthorized) {
		t.Fatal("revoked admin accepted", err)
	}
}
