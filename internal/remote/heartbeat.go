package remote

import (
	"context"
	"netgo/internal/model"
	"time"
)

type HeartbeatResult struct {
	Authorization *Authorization `json:"authorization,omitempty"`
}

// Heartbeat observes the host's current session in the same transaction. A
// missing authorization means the host must retire that session, not retry it.
func (m *Manager) Heartbeat(ctx context.Context, c model.Credential, boot, sessionID string) (HeartbeatResult, error) {
	var result HeartbeatResult
	validate := func(st *model.State) (time.Time, error) {
		now := m.now()
		if e := current(st, c, now); e != nil {
			return now, e
		}
		h, ok := st.Hosts[c.DeviceID]
		if !ok || h.ID != c.DeviceID || h.Boot != boot || !h.Enabled {
			return now, ErrUnavailable
		}
		if _, ok := activeLease(st, c.DeviceID, now); !ok {
			return now, ErrUnavailable
		}
		return now, nil
	}
	if sessionID == "" {
		if idle, err := m.Store.RemoteIdleHeartbeat(ctx, c, validate); err != nil || idle {
			return result, err
		}
	}
	err := m.Store.RemoteHostUpdate(ctx, c, c.DeviceID, func(st *model.State) error {
		now, err := validate(st)
		if err != nil {
			return err
		}
		h := st.Hosts[c.DeviceID]
		for _, r := range st.RemoteSessions {
			if m.valid(st, r, now) {
				if r.ID != sessionID {
					continue
				}
				a, err := m.authorization(st, r)
				if err != nil {
					return err
				}
				result.Authorization = &a
			} else if r.Close(now, "authorization_expired") {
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
