package remote

import (
	"context"
	"math"
	"netgo/internal/model"
	"netgo/internal/store"
	"sort"
	"time"
)

// HostSummary is a live view of a registered host. Availability and effective
// permissions use server time and are never persisted by clients.
type HostSummary struct {
	Revision              uint64    `json:"revision"`
	ID                    string    `json:"id"`
	Name                  string    `json:"name"`
	Platform              string    `json:"platform"`
	Capabilities          uint32    `json:"capabilities"`
	RequireConsent        bool      `json:"require_consent"`
	LastSeen              time.Time `json:"last_seen"`
	Status                string    `json:"status"`
	AvailableCapabilities uint32    `json:"available_capabilities"`
	// Current desktop adapters capture a signed-in user's desktop. Registration
	// and a live VPN cannot attest OS capture permission or secure-desktop access.
	DesktopScope string `json:"desktop_scope"`
	// Advisory only: Acquire rechecks live permissions and quota atomically.
	ConnectError string `json:"connect_error"`
}

type GrantSummary struct {
	model.RemoteGrant
	Active bool `json:"active"`
}

func hostStatus(st *model.State, h model.Host, now time.Time) string {
	if !h.Enabled {
		return "disabled"
	}
	if now.Before(h.LastSeen) || now.Sub(h.LastSeen) >= HeartbeatTimeout {
		return "offline"
	}
	d, ok := st.Devices[h.ID]
	u, exists := st.Users[d.UserID]
	if !ok || !exists || !u.Active(now) {
		return "vpn_offline"
	}
	if _, ok := activeLease(st, h.ID, now); !ok {
		return "vpn_offline"
	}
	return "ready"
}

func grantActive(g model.RemoteGrant, now time.Time) bool {
	return g.ExpiresAt.IsZero() || now.Before(g.ExpiresAt)
}

type Inventory struct {
	NextAfter      string        `json:"next_after"`
	Hosts          []HostSummary `json:"hosts"`
	NextGeneration uint64        `json:"next_generation"`
}

func (m *Manager) List(ctx context.Context, c model.Credential, after string) (Inventory, error) {
	page, err := m.Store.RemoteInventory(ctx, c, after)
	if err != nil {
		return Inventory{}, err
	}
	return m.nativeInventory(c, page)
}

func (m *Manager) Lookup(ctx context.Context, c model.Credential, host string) (Inventory, error) {
	page, err := m.Store.RemoteInventoryTarget(ctx, c, host)
	if err != nil {
		return Inventory{}, err
	}
	return m.nativeInventory(c, page)
}

func (m *Manager) nativeInventory(c model.Credential, page store.NativeInventory) (Inventory, error) {
	out, err := m.inventory(c, page.State, page.Generation, false)
	if err != nil {
		return out.Inventory, err
	}
	hosts := out.Hosts[:0]
	for _, h := range out.Hosts {
		if page.Hosts[h.ID] {
			hosts = append(hosts, h)
		}
	}
	out.Hosts = hosts
	out.NextAfter = page.NextAfter
	return out.Inventory, nil
}

type LiveSession struct {
	ID             string `json:"id"`
	UserID         string `json:"user_id"`
	HostID         string `json:"host_id"`
	GrantID        string `json:"grant_id"`
	PolicyRevision uint64 `json:"policy_revision"`
	Capabilities   uint32 `json:"capabilities"`
	State          string `json:"state"`
}

type InventoryPage struct {
	Hosts     []HostSummary     `json:"hosts"`
	Sessions  []LiveSession     `json:"sessions"`
	NextAfter string            `json:"next_after"`
	Users     map[string]string `json:"users"`
}

func (m *Manager) AdminList(ctx context.Context, c model.Credential, after, search string) (InventoryPage, error) {
	st, next, err := m.Store.AdminRemotePage(ctx, c, after, search)
	if err != nil {
		return InventoryPage{}, err
	}
	if st.Users[c.UserID].Role != "admin" {
		return InventoryPage{}, model.ErrForbidden
	}
	inventory, err := m.inventory(c, st, 0, true)
	labels := make(map[string]string, len(st.Users))
	for id, u := range st.Users {
		labels[id] = u.Alias
	}
	return InventoryPage{Hosts: inventory.Hosts, Sessions: inventory.Sessions, NextAfter: next, Users: labels}, err
}

// Sessions are an admin-only view; native discovery exposes host capabilities.
type inventoryView struct {
	Inventory
	Sessions []LiveSession
}

func (m *Manager) inventory(c model.Credential, state model.State, lastGeneration uint64, includeSessions bool) (inventoryView, error) {
	out := inventoryView{Inventory: Inventory{Hosts: []HostSummary{}}, Sessions: []LiveSession{}}
	e := func(st *model.State) error {
		now := m.now()
		if e := current(st, c, now); e != nil {
			return e
		}
		m.sweep(st, now)
		admin := st.Users[c.UserID].Role == "admin"
		allowed := map[string]bool{c.DeviceID: true}
		for _, g := range st.RemoteGrants {
			if admin || g.UserID == c.UserID {
				allowed[g.HostID] = true
			}
		}
		busy := map[string]bool{}
		active := 0
		for _, r := range st.RemoteSessions {
			if r.State != "closed" {
				busy[r.HostID] = true
				if r.UserID == c.UserID {
					active++
				}
			}
		}
		for _, h := range st.Hosts {
			if admin || allowed[h.ID] {
				summary := HostSummary{ID: h.ID, Revision: h.Revision, Name: h.Name, Platform: h.Platform, Capabilities: h.Capabilities, RequireConsent: h.RequireConsent, LastSeen: h.LastSeen, Status: hostStatus(st, h, now), DesktopScope: "user_session"}
				if summary.Status == "ready" && busy[h.ID] {
					summary.Status = "busy"
				}
				g, granted := st.RemoteGrants[model.Hash(c.UserID+":"+h.ID)]
				if granted && grantActive(g, now) && h.ID != c.DeviceID {
					summary.AvailableCapabilities = g.Capabilities & h.Capabilities
				}
				if !includeSessions && summary.AvailableCapabilities != 0 {
					if st.Users[c.UserID].MaxRemoteSessions == 0 {
						summary.ConnectError = ErrDisabled.Error()
					} else if active >= st.Users[c.UserID].MaxRemoteSessions {
						summary.ConnectError = ErrLimit.Error()
					}
				}
				out.Hosts = append(out.Hosts, summary)
			}
		}
		for _, r := range st.RemoteSessions {
			if includeSessions && r.State != "closed" {
				out.Sessions = append(out.Sessions, LiveSession{ID: r.ID, UserID: r.UserID, HostID: r.HostID, GrantID: r.GrantID, PolicyRevision: r.PolicyRevision, Capabilities: r.Capabilities, State: r.State})
			}
		}
		if lastGeneration < math.MaxInt64 {
			out.NextGeneration = lastGeneration + 1
		}
		return nil
	}(&state)
	sort.Slice(out.Hosts, func(i, j int) bool { return out.Hosts[i].ID < out.Hosts[j].ID })
	sort.Slice(out.Sessions, func(i, j int) bool { return out.Sessions[i].ID < out.Sessions[j].ID })
	return out, e
}
