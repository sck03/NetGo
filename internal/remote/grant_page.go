package remote

import (
	"context"
	"netgo/internal/model"
)

type GrantPage struct {
	Grants    []GrantSummary    `json:"grants"`
	Users     map[string]string `json:"users"`
	NextAfter string            `json:"next_after"`
}

func (m *Manager) AdminGrants(ctx context.Context, c model.Credential, host, user, after string) (GrantPage, error) {
	page, err := m.Store.AdminGrantPage(ctx, c, host, user, after)
	if err != nil {
		return GrantPage{}, err
	}
	now := m.now()
	if err = current(&page.Caller, c, now); err != nil {
		return GrantPage{}, err
	}
	if page.Caller.Users[c.UserID].Role != "admin" {
		return GrantPage{}, model.ErrForbidden
	}
	out := GrantPage{Grants: make([]GrantSummary, 0, len(page.Grants)), Users: page.Users, NextAfter: page.NextAfter}
	for _, g := range page.Grants {
		out.Grants = append(out.Grants, GrantSummary{RemoteGrant: g, Active: grantActive(g, now)})
	}
	return out, nil
}
