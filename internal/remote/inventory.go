package remote

import (
	"context"
	"math"
	"netgo/internal/model"
	"netgo/internal/store"
	"sort"
	"time"
)

// HostInfo contains the common discovery fields, evaluated at server time.
// Registration cannot attest OS capture permission or secure-desktop access.
type HostInfo struct {
	ID             string `json:"id"`
	Name           string `json:"name"`
	Capabilities   uint32 `json:"capabilities"`
	RequireConsent bool   `json:"require_consent"`
	Status         string `json:"status"`
	DesktopScope   string `json:"desktop_scope"`
}

type HostSummary struct {
	HostInfo
	Revision uint64    `json:"revision"`
	Platform string    `json:"platform"`
	LastSeen time.Time `json:"last_seen"`
}

// NativeHost contains only discovery and connection advice. Acquire checks
// live permissions and quota again in its write transaction.
type NativeHost struct {
	HostInfo
	AvailableCapabilities uint32 `json:"available_capabilities"`
	ConnectError          string `json:"connect_error"`
}

type GrantSummary struct {
	model.RemoteGrant
	Active bool `json:"active"`
}

// Build once per snapshot. Reusing this across transactions could keep stale leases alive.
func leasedDevices(st *model.State, now time.Time) map[string]bool {
	leased := make(map[string]bool, len(st.Leases))
	for _, l := range st.Leases {
		if matchesLease(st.Devices[l.DeviceID], l, now) {
			leased[l.DeviceID] = true
		}
	}
	return leased
}

func hostFresh(h model.Host, now time.Time) bool {
	return !now.Before(h.LastSeen) && now.Sub(h.LastSeen) < HeartbeatTimeout
}

func hostStatus(st *model.State, h model.Host, leased bool, now time.Time) string {
	if !h.Enabled {
		return "disabled"
	}
	if !hostFresh(h, now) {
		return "offline"
	}
	d, ok := st.Devices[h.ID]
	u, exists := st.Users[d.UserID]
	if !leased || !ok || !exists || !u.Active(now) {
		return "vpn_offline"
	}
	return "ready"
}

func grantActive(g model.RemoteGrant, now time.Time) bool {
	return g.ExpiresAt.IsZero() || now.Before(g.ExpiresAt)
}

type Inventory struct {
	NextAfter      string       `json:"next_after"`
	Hosts          []NativeHost `json:"hosts"`
	NextGeneration uint64       `json:"next_generation"`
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
	out := Inventory{NextAfter: page.NextAfter, Hosts: make([]NativeHost, 0, len(page.Hosts))}
	st := &page.State
	now := m.now()
	if err := current(st, c, now); err != nil {
		return Inventory{}, err
	}
	m.sweep(st, now)
	if page.Generation < math.MaxInt64 {
		out.NextGeneration = page.Generation + 1
	}
	user := st.Users[c.UserID]
	active := 0
	busy := make(map[string]bool)
	for _, r := range st.RemoteSessions {
		if r.State == "closed" {
			continue
		}
		busy[r.HostID] = true
		if r.UserID == c.UserID {
			active++
		}
	}
	// The dependency graph may include hosts outside the requested page.
	leased := leasedDevices(st, now)
	for id, visible := range page.Hosts {
		h, exists := st.Hosts[id]
		if !visible || !exists {
			continue
		}
		g, granted := st.RemoteGrants[model.Hash(c.UserID+":"+id)]
		if user.Role != "admin" && id != c.DeviceID && !granted {
			continue
		}
		item := NativeHost{HostInfo: discoveryHost(st, h, busy[id], leased[id], now)}
		if granted && grantActive(g, now) && id != c.DeviceID {
			item.AvailableCapabilities = g.Capabilities & h.Capabilities
			if item.AvailableCapabilities != 0 {
				switch {
				case user.MaxRemoteSessions == 0:
					item.ConnectError = ErrDisabled.Error()
				case active >= user.MaxRemoteSessions:
					item.ConnectError = ErrLimit.Error()
				}
			}
		}
		out.Hosts = append(out.Hosts, item)
	}
	sort.Slice(out.Hosts, func(i, j int) bool { return out.Hosts[i].ID < out.Hosts[j].ID })
	return out, nil
}

func discoveryHost(st *model.State, h model.Host, busy, leased bool, now time.Time) HostInfo {
	status := hostStatus(st, h, leased, now)
	if status == "ready" && busy {
		status = "busy"
	}
	return HostInfo{ID: h.ID, Name: h.Name, Capabilities: h.Capabilities, RequireConsent: h.RequireConsent, Status: status, DesktopScope: "user_session"}
}

type LiveSession struct {
	ID             string `json:"id"`
	UserID         string `json:"user_id"`
	ControllerID   string `json:"controller_id"`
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
	now := m.now()
	if err := current(&st, c, now); err != nil {
		return InventoryPage{}, err
	}
	m.sweep(&st, now)
	out := InventoryPage{Hosts: make([]HostSummary, 0, len(st.Hosts)), Sessions: []LiveSession{}, NextAfter: next, Users: make(map[string]string, len(st.Users))}
	for id, u := range st.Users {
		out.Users[id] = u.Alias
	}
	busy := make(map[string]bool)
	for _, r := range st.RemoteSessions {
		if r.State == "closed" {
			continue
		}
		busy[r.HostID] = true
		out.Sessions = append(out.Sessions, LiveSession{ID: r.ID, UserID: r.UserID, ControllerID: r.ControllerID, HostID: r.HostID, GrantID: r.GrantID, PolicyRevision: r.PolicyRevision, Capabilities: r.Capabilities, State: r.State})
	}
	leased := leasedDevices(&st, now)
	for _, h := range st.Hosts {
		out.Hosts = append(out.Hosts, HostSummary{HostInfo: discoveryHost(&st, h, busy[h.ID], leased[h.ID], now), Revision: h.Revision, Platform: h.Platform, LastSeen: h.LastSeen})
	}
	sort.Slice(out.Hosts, func(i, j int) bool { return out.Hosts[i].ID < out.Hosts[j].ID })
	sort.Slice(out.Sessions, func(i, j int) bool { return out.Sessions[i].ID < out.Sessions[j].ID })
	return out, nil
}
