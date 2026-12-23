package remote

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"math"
	"net"
	"netgo/internal/model"
	"netgo/internal/remote/ticket"
	"netgo/internal/session"
	"netgo/internal/store"
	"time"
)

type Request struct {
	HostID       string `json:"host_id"`
	Generation   uint64 `json:"generation"`
	Capabilities uint32 `json:"capabilities"`
}
type Authorization struct {
	Session       model.RemoteSession `json:"session"`
	Ticket        string              `json:"ticket"`
	SiteKey       string              `json:"site_key"`
	HostKey       string              `json:"host_key"`
	ControllerKey string              `json:"controller_key"`
	Endpoint      string              `json:"endpoint"`
	ServerUnixMS  int64               `json:"server_unix_ms"`
}

// verifyPeers runs outside SQLite transactions; the transaction rechecks all
// identity/lease values against the authenticated result before issuing a grant.
func (m *Manager) verifyPeers(ctx context.Context, c model.Credential, host string, st *model.State) (map[string]session.Binding, error) {
	if m.Peers == nil {
		return nil, ErrUnavailable
	}
	if e := current(st, c, m.now()); e != nil {
		return nil, e
	}
	// Verify both endpoints concurrently. Join both lookups before returning and
	// publish results only here, never from a goroutine using the transaction state.
	ids := [2]string{c.DeviceID, host}
	for _, id := range ids {
		if st.Devices[id].PeerID == "" {
			return nil, ErrUnavailable
		}
	}
	type result struct {
		id      string
		binding session.Binding
		err     error
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	results := make(chan result, len(ids))
	for _, id := range ids {
		go func() {
			p, err := m.Peers.Verify(ctx, st.Devices[id].PeerID)
			results <- result{id, p, err}
		}()
	}
	out := make(map[string]session.Binding, len(ids))
	var failure error
	for range ids {
		r := <-results
		if failure != nil {
			continue
		}
		p := r.binding
		out[r.id] = p
		if r.err != nil {
			failure = model.ControlFailure(r.err)
		} else if !p.Connected || p.Expired || !checkPeer(st, r.id, out) || net.ParseIP(p.IP) == nil {
			failure = ErrUnavailable
		}
		if failure != nil {
			cancel()
		}
	}
	if failure != nil {
		return nil, failure
	}
	return out, nil
}

func checkPeer(st *model.State, id string, peers map[string]session.Binding) bool {
	d := st.Devices[id]
	p, ok := peers[id]
	return ok && d.UserID == p.UserID && d.WireGuardKey == p.PublicKey && d.PeerID == p.ID && d.IP == p.IP
}

func (m *Manager) Acquire(ctx context.Context, c model.Credential, req Request, key string) (Authorization, error) {
	var out Authorization
	if req.Generation == 0 || req.Generation > math.MaxInt64 || !capabilities(req.Capabilities) || len(key) < 16 || len(key) > 128 || req.HostID == c.DeviceID {
		return out, errors.New("invalid_remote_request")
	}
	st, e := m.Store.RemoteTargetView(ctx, c, "", req.HostID)
	if e != nil {
		return out, e
	}
	peers, e := m.verifyPeers(ctx, c, req.HostID, &st)
	if e != nil {
		return out, e
	}
	fingerprint := model.Hash(fmt.Sprintf("%s|%s|%s|%d|%d", c.UserID, c.DeviceID, req.HostID, req.Generation, req.Capabilities))
	opKey := model.Hash(c.UserID + ":" + c.DeviceID + ":" + key)
	e = m.Store.RemoteAcquireUpdate(ctx, c, req.HostID, opKey, m.now(), func(st *model.State, limits store.RemoteAcquireLimits) error {
		now := m.now()
		if e := current(st, c, now); e != nil {
			return e
		}
		m.sweep(st, now)
		if !checkPeer(st, c.DeviceID, peers) || !checkPeer(st, req.HostID, peers) {
			return model.ErrForbidden
		}
		if op, ok := st.RemoteOperations[opKey]; ok && now.Before(op.ExpiresAt) {
			r, exists := st.RemoteSessions[op.SessionID]
			if op.Fingerprint != fingerprint || !exists || !m.valid(st, r, now) {
				return model.ErrConflict
			}
			var e error
			out, e = m.authorization(st, r)
			return e
		}
		h, ok := st.Hosts[req.HostID]
		if !ok || hostStatus(st, h, now) != "ready" {
			return ErrUnavailable
		}
		g, ok := st.RemoteGrants[model.Hash(c.UserID+":"+h.ID)]
		if !ok || (!g.ExpiresAt.IsZero() && !now.Before(g.ExpiresAt)) || req.Capabilities & ^(g.Capabilities&h.Capabilities) != 0 {
			return model.ErrForbidden
		}
		cl, cok := activeLease(st, c.DeviceID, now)
		hl, hok := activeLease(st, h.ID, now)
		if !cok || !hok || st.Devices[c.DeviceID].ClientType == "admin" {
			return model.ErrForbidden
		}
		active := 0
		if req.Generation <= limits.Generation {
			return model.ErrConflict
		}
		for _, r := range st.RemoteSessions {
			if r.State != "closed" {
				if r.HostID == h.ID {
					return ErrBusy
				}
				if r.UserID == c.UserID {
					active++
				}
			}
		}
		if st.Users[c.UserID].MaxRemoteSessions == 0 {
			return ErrDisabled
		}
		if active >= st.Users[c.UserID].MaxRemoteSessions {
			return ErrLimit
		}
		if limits.Retained >= 65536 {
			return ErrCapacity
		}
		hostKey, e := decode(h.TransportKey, 32)
		if e != nil {
			return e
		}
		controllerKey, e := decode(st.Devices[c.DeviceID].PublicKey, 32)
		if e != nil {
			return e
		}
		boot, e := decode(h.Boot, 16)
		if e != nil {
			return e
		}
		binding, e := (ticket.Binding{SiteID: m.SiteID, UserID: c.UserID, ControllerID: c.DeviceID, HostID: h.ID, SiteKey: [32]byte(m.Key.Public().(ed25519.PublicKey)), ControllerKey: [32]byte(controllerKey), HostKey: [32]byte(hostKey), HostBoot: [16]byte(boot)}).Digest()
		if e != nil {
			return e
		}
		var id [16]byte
		if _, e = rand.Read(id[:]); e != nil {
			return e
		}
		r := model.RemoteSession{ID: base64.RawURLEncoding.EncodeToString(id[:]), UserID: c.UserID, ControllerID: c.DeviceID, HostID: h.ID, HostBoot: h.Boot, GrantID: g.ID, Binding: base64.RawURLEncoding.EncodeToString(binding[:]), Generation: req.Generation, PolicyRevision: g.Revision, Sequence: 1, Capabilities: req.Capabilities, RequireConsent: h.RequireConsent, CreatedAt: now.Truncate(time.Millisecond), IssuedAt: now, ExpiresAt: m.expiry(st, c, cl, hl, g, now), State: "issued", ControllerLease: cl.ID, HostLease: hl.ID, ControllerAuth: c.TokenHash}
		if !r.ExpiresAt.After(now) {
			return model.ErrForbidden
		}
		st.RemoteSessions[r.ID] = r
		st.RemoteOperations[opKey] = model.RemoteOperation{Fingerprint: fingerprint, SessionID: r.ID, ExpiresAt: now.Add(10 * time.Minute)}
		st.Record(c.UserID, "remote.session.issue", r.ID)
		out, e = m.authorization(st, r)
		return e
	})
	return out, e
}
