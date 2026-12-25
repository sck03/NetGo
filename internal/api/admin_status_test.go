package api

import (
	"netgo/internal/model"
	"testing"
	"time"
)

func TestAdminUserStatusMatchesAuthorization(t *testing.T) {
	now := time.Date(2026, 11, 29, 0, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		user   model.User
		status string
	}{
		{model.User{}, "active"},
		{model.User{ExpiresAt: now}, "expired"},
		{model.User{ExpiresAt: now.Add(time.Second)}, "active"},
		{model.User{Disabled: true, ExpiresAt: now}, "disabled"},
		{model.User{Disabled: true, DeletePending: true}, "deleting"},
	} {
		got := adminUsers(map[string]model.User{"u": tc.user}, now)["u"]
		if got.Status != tc.status || tc.user.Active(now) != (tc.status == "active") {
			t.Fatalf("%+v: %s", tc.user, got.Status)
		}
	}
}
