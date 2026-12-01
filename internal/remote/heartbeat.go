package remote

import (
	"context"
	"netgo/internal/model"
)

type HeartbeatResult struct {
	Authorization *Authorization `json:"authorization,omitempty"`
}

// Heartbeat observes the host's current session in the same transaction. A
// missing authorization means the host must retire that session, not retry it.
func (m *Manager) Heartbeat(ctx context.Context, c model.Credential, boot, sessionID string) (HeartbeatResult, error) {
	var result HeartbeatResult
	err := m.Store.RemoteTargetUpdate(ctx, c, sessionID, c.DeviceID, func(st *model.State) error {
		now := m.now()
		if e := current(st, c, now); e != nil {
			return e
		}
		h, ok := st.Hosts[c.DeviceID]
		if !ok || h.Boot != boot || !h.Enabled {
			return ErrUnavailable
		}
		if _, ok := activeLease(st, c.DeviceID, now); !ok {
			return ErrUnavailable
		}
		if r, ok := st.RemoteSessions[sessionID]; ok && r.HostID == c.DeviceID && r.HostBoot == boot {
			if m.valid(st, r, now) {
				a, err := m.authorization(st, r)
				if err != nil {
					return err
				}
				result.Authorization = &a
			} else if r.State != "closed" {
				r.Close(now)
				st.RemoteSessions[r.ID] = r
				st.Record("system", "remote.session.expire", r.ID)
			}
		}
		h.LastSeen = now
		st.Hosts[h.ID] = h
		return nil
	})
	return result, err
}
