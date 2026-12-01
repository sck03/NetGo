package client

import (
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
)

// Status describes the current connection only. Saved profiles and reconnect
// preferences have their own lifetime and are never inferred from a stale lease.
type Status struct {
	Generation       uint64             `json:"generation"`
	State            string             `json:"state"`
	Error            string             `json:"error"`
	SiteID           string             `json:"site_id"`
	Control          string             `json:"control"`
	ControlCandidate string             `json:"control_candidate"`
	Data             netbird.DataStatus `json:"data"`
	Lease            model.Lease        `json:"lease"`
	Internet         bool               `json:"internet"`
	RemoteReady      bool               `json:"remote_ready"`
	RemoteActive     bool               `json:"remote_active"`
	ProfilesRevision uint64             `json:"profiles_revision"`
}

func (s *Status) reset(state, message string) {
	*s = Status{Generation: s.Generation, State: state, Error: message}
}

func (c *Controller) Status() Status {
	c.mu.Lock()
	defer c.mu.Unlock()
	s := c.status
	s.ProfilesRevision = c.profilesRevision
	// Recovery blocks new sessions, but the active remote worker still owns its
	// authorization watchdog. UI polling must not terminate that worker early.
	s.RemoteActive = c.remote != nil && c.remote.ctx.Err() == nil && c.remote.site == s.SiteID && s.Lease.ID != "" && (s.State == "connected" || s.State == "negotiating" || s.State == "recovering")
	s.RemoteReady = s.RemoteActive && s.State != "recovering"
	if s.State == "" {
		s.State = "disconnected"
	}
	return s
}

func (c *Controller) set(gen uint64, fn func(*Status)) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.status.Generation == gen {
		fn(&c.status)
	}
}

func (c *Controller) finish(gen uint64, err error, cancelled bool) {
	c.set(gen, func(s *Status) {
		s.reset("disconnected", "")
		if c.cleanupFailed {
			s.reset("failed", "engine_cleanup_failed")
		} else if err != nil && !cancelled {
			s.reset("failed", err.Error())
		}
	})
}
