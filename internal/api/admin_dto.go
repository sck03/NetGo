package api

import (
	"netgo/internal/diagnostics"
	"netgo/internal/model"
	"netgo/internal/site"
	"time"
)

// Response DTOs also generate the TypeScript contract used by the admin UI.
type AdminPageState struct {
	Users            map[string]AdminUser      `json:"users"`
	Resources        map[string]model.Resource `json:"resources"`
	Devices          map[string]model.Device   `json:"devices"`
	Leases           map[string]model.Lease    `json:"leases"`
	Revision         uint64                    `json:"revision"`
	ObservedRevision uint64                    `json:"observed_revision"`
	LastError        string                    `json:"last_error"`
	Runtime          diagnostics.RuntimeReport `json:"runtime"`
	Network          site.Access               `json:"network"`
	NextAfter        string                    `json:"next_after"`
}

// Derived account status is a response field, never stored in the database.
type AdminUser struct {
	model.User
	Status string `json:"status"`
}
type AdminCreated struct {
	User     AdminUser `json:"user"`
	Password string    `json:"initial_password"`
}

func adminUser(user model.User, now time.Time) AdminUser {
	return AdminUser{User: user, Status: user.Status(now)}
}

func adminUsers(users map[string]model.User, now time.Time) map[string]AdminUser {
	result := make(map[string]AdminUser, len(users))
	for id, user := range users {
		result[id] = adminUser(user, now)
	}
	return result
}

type AdminSummary struct {
	Counts           map[string]int            `json:"counts"`
	Revision         uint64                    `json:"revision"`
	ObservedRevision uint64                    `json:"observed_revision"`
	LastError        string                    `json:"last_error"`
	Runtime          diagnostics.RuntimeReport `json:"runtime"`
}
