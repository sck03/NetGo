package session

import (
	"context"
	"encoding/json"
	"errors"
	"netgo/internal/gateway"
	"netgo/internal/model"
	"slices"
	"sort"
	"time"
)

// Both admission and renewal use the current account and resource snapshot.
// An empty selection allows overlay admission without granting LAN access.
func (m *Manager) configureLease(lease *model.Lease, st *model.State, c model.Credential, now time.Time) error {
	if m.TTL <= 0 || m.TTL > 120*time.Second {
		return errors.New("invalid lease TTL")
	}
	user := st.Users[c.UserID]
	lease.ExpiresAt = now.Add(m.TTL)
	if !user.ExpiresAt.IsZero() && user.ExpiresAt.Before(lease.ExpiresAt) {
		lease.ExpiresAt = user.ExpiresAt
	}
	if c.ExpiresAt.Before(lease.ExpiresAt) {
		lease.ExpiresAt = c.ExpiresAt
	}
	lease.Resources = make([]model.Resource, 0, len(user.Resources))
	for _, id := range user.Resources {
		if r, ok := st.Resources[id]; ok && r.Enabled {
			lease.Resources = append(lease.Resources, r)
		}
	}
	return nil
}

// Called only under Manager.mu. Capacity is updated from the serialized delta,
// avoiding a full policy serialization for every unchanged lease renewal.
func (m *Manager) refreshLease(ctx context.Context, next model.Lease, encodedBytes int) (bool, error) {
	renewer, ok := m.Gate.(gateway.Renewer)
	if !ok || m.lastApply.IsZero() {
		return false, nil
	}
	i := sort.Search(len(m.applied), func(i int) bool { return m.applied[i].ID >= next.ID })
	if i == len(m.applied) || m.applied[i].ID != next.ID {
		return false, nil
	}
	old := m.applied[i]
	if !old.SameAccess(next) {
		return false, nil
	}
	before, err := json.Marshal(old)
	if err != nil {
		return false, err
	}
	size := m.appliedBytes + encodedBytes - len(before)
	if size > gateway.MaxPolicyBytes {
		return false, gateway.ErrCapacity
	}
	handled, err := renewer.Renew(ctx, next)
	if err == nil && handled {
		m.applied[i], m.appliedBytes = next, size
		m.lastApply = m.now()
	}
	return handled, err
}

// Return whether the gate was touched, including failed applies. A declined
// incremental refresh always forces a rebuild, even if the cache looks current.
func (m *Manager) applyPolicy(ctx context.Context, leases []model.Lease, force bool) (bool, error) {
	sort.Slice(leases, func(i, j int) bool { return leases[i].ID < leases[j].ID })
	if !force && !m.lastApply.IsZero() && m.now().Sub(m.lastApply) < time.Minute && slices.EqualFunc(m.applied, leases, model.Lease.Equal) {
		return false, nil
	}
	data, err := gateway.EncodePolicy(leases)
	if err != nil {
		return false, err
	}
	if err = m.Gate.Apply(ctx, leases); err != nil {
		return true, err
	}
	m.applied, m.appliedBytes, m.lastApply = leases, len(data), m.now()
	return true, nil
}
