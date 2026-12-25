package api

import (
	"netgo/internal/accounts"
	"netgo/internal/diagnostics"
	"netgo/internal/model"
	"netgo/internal/site"
	"time"
)

// Response DTOs also generate the TypeScript contract used by the admin UI.
type AdminPageState struct {
	ResourceNames map[string]string         `json:"resource_names"`
	Users         map[string]AdminUser      `json:"users"`
	Resources     map[string]model.Resource `json:"resources"`
	Network       *site.Access              `json:"network,omitempty"`
	NextAfter     string                    `json:"next_after"`
}

// Derived account status is a response field, never stored in the database.
type AdminUser struct {
	accounts.UpdateUserRequest
	model.CleanupRetry
	ID            string `json:"id"`
	Alias         string `json:"alias"`
	Email         string `json:"email"`
	DeletePending bool   `json:"delete_pending"`
	Status        string `json:"status"`
}
type AdminCreated struct {
	User     AdminUser `json:"user"`
	Password string    `json:"initial_password"`
}

func adminUser(user model.User, now time.Time) AdminUser {
	return AdminUser{
		UpdateUserRequest: accounts.Editable(user), CleanupRetry: user.CleanupRetry,
		ID: user.ID, Alias: user.Alias, Email: user.Email, DeletePending: user.DeletePending, Status: user.Status(now),
	}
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
