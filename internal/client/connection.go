package client

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"netgo/internal/controlpath"
	"netgo/internal/identity"
	"netgo/internal/model"
	"netgo/internal/site"
	"os"
	"strings"
	"time"
)

// Starting the process does not imply that its network engine is ready.
func connectEngine(ctx context.Context, engine Engine, p site.Profile, token string) error {
	if err := engine.Login(ctx, p, token); err != nil {
		return err
	}
	if err := engine.Up(ctx, p); err != nil {
		return err
	}
	return engine.WaitConnected(ctx, p)
}

func (c *Controller) run(ctx context.Context, gen uint64, p site.Profile, alias string, password *string, replace, internet bool) (result error) {
	defer func() { *password = "" }()
	selector, e := controlpath.New(p)
	if e != nil {
		return e
	}
	defer func() { selector.CloseIdleConnections() }()
	if _, e = selector.Select(ctx); e != nil {
		return e
	}
	c.set(gen, func(s *Status) {
		s.Control = selector.Current().Kind
		s.ControlCandidate = selector.Current().ID
		s.State = "authenticating"
	})
	scope := site.AccountScope(p.ID, alias)
	seed, e := c.Vault.Read(scope)
	if e != nil {
		if !os.IsNotExist(e) {
			return e
		}
		seed = make([]byte, ed25519.SeedSize)
		if _, e = rand.Read(seed); e != nil {
			return e
		}
		if e = c.Vault.Write(scope, seed); e != nil {
			return e
		}
	}
	defer func() { clear(seed) }()
	if len(seed) != ed25519.SeedSize {
		return errors.New("invalid protected device key")
	}
	pk := ed25519.NewKeyFromSeed(seed)
	defer func() { clear(pk) }()
	engineProfile := func() site.Profile { v := p; v.ID = scope; return v }
	loginCtx, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	wg, e := c.Engine.Prepare(loginCtx, engineProfile())
	if e != nil {
		return e
	}
	defer func() {
		cleanup, done := context.WithTimeout(context.Background(), 5*time.Second)
		defer done()
		if err := c.Engine.Down(cleanup); err != nil {
			c.mu.Lock()
			c.cleanupFailed = true
			c.mu.Unlock()
			result = errors.New("engine_cleanup_failed")
		}
	}()
	remote := &Remote{HTTP: selector.Client(), Origin: p.Origin, Private: pk, Now: selector.Now}
	verifier := model.ID()
	begin := identity.Begin{SiteID: p.ID, PublicKey: base64.RawURLEncoding.EncodeToString(pk.Public().(ed25519.PublicKey)), WireGuardKey: wg, Challenge: model.Challenge(verifier)}
	var transaction identity.Transaction
	if e = remote.Call(loginCtx, "POST", "/netgo/v2/auth/transactions", begin, &transaction, ""); e != nil {
		return e
	}
	transaction.Begin = begin
	proof := identity.Proof(transaction)
	sign := func(s string) string { return base64.RawURLEncoding.EncodeToString(ed25519.Sign(pk, []byte(s))) }
	if e = remote.Call(loginCtx, "POST", "/netgo/v2/auth/transactions/"+transaction.ID+"/complete", map[string]string{"Alias": alias, "Password": *password, "Signature": sign(proof)}, nil, ""); e != nil {
		return e
	}
	var auth identity.Result
	if e = remote.Call(loginCtx, "POST", "/netgo/v2/auth/transactions/"+transaction.ID+"/exchange", map[string]string{"Verifier": verifier, "Signature": sign(proof + "\nexchange\n" + verifier)}, &auth, ""); e != nil {
		return e
	}
	remote.Token = auth.Token
	// Only the authenticated site may update discovery addresses. Probe before
	// committing so a broken published candidate set cannot strand the profile.
	p, selector, e = c.synchronizeProfile(loginCtx, remote, p, selector)
	if e != nil {
		return e
	}
	remote.HTTP = selector.Client()
	remote.Now = selector.Now
	if engine, ok := c.Engine.(InternetEngine); ok {
		if e = engine.ConfigureInternet(loginCtx, internet, p.InternetDNS); e != nil {
			return e
		}
	} else if internet {
		return errors.New("internet_not_supported")
	}
	c.set(gen, func(s *Status) { s.Control = selector.Current().Kind; s.ControlCandidate = selector.Current().ID })
	if e = connectEngine(loginCtx, c.Engine, engineProfile(), auth.IDToken); e != nil {
		return e
	}
	var peer struct{ ID string }
	if e = remote.Call(loginCtx, "GET", "/netgo/v2/peer", nil, &peer, ""); e != nil {
		return e
	}
	lease, e := remote.acquireLease(loginCtx, peer.ID, gen, replace)
	if e != nil {
		return e
	}
	defer func() {
		cleanup, done := context.WithTimeout(context.Background(), 5*time.Second)
		defer done()
		_ = remote.Call(cleanup, "DELETE", "/netgo/v2/sessions/"+lease.ID, nil, nil, "")
	}()
	// Never unmarshal renewals into slices shared with Status. Publish only installed routes.
	install := func(parent context.Context, next model.Lease) error {
		selected, err := SelectedResources(next.Resources, internet)
		if err != nil {
			return err
		}
		if err = applySelectedRoutes(parent, c.Engine, selected); err != nil {
			return err
		}
		next.Resources = selected
		lease = next
		return nil
	}
	if e = install(loginCtx, lease); e != nil {
		return e
	}
	if e = loginCtx.Err(); e != nil {
		return e
	}
	if e = c.saveVerifiedLogin(gen, p, alias, *password, internet); e != nil {
		return e
	}
	*password = ""
	c.set(gen, func(s *Status) {
		s.State = "negotiating"
		s.Lease = lease
		if len(lease.Resources) == 0 {
			s.State = "connected"
		}
	})
	remoteConnection := c.attachRemote(ctx, p.ID, scope, auth, pk, remote)
	defer c.detachRemote(remoteConnection)
	restoreEngine := func(token string) error {
		recovery, cancel := context.WithTimeout(ctx, min(20*time.Second, lease.ExpiresAt.Sub(selector.Now())))
		defer cancel()
		if err := connectEngine(recovery, c.Engine, engineProfile(), token); err != nil {
			return err
		}
		return applySelectedRoutes(recovery, c.Engine, lease.Resources)
	}
	tick := time.NewTicker(5 * time.Second)
	defer tick.Stop()
	lastRenew := time.Now()
	var refreshAt time.Time
	refreshFailed := false
	needsRestore := false
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-tick.C:
			if !selector.Now().Before(lease.ExpiresAt) {
				return errors.New("lease_expired")
			}
			if !selector.Now().Before(auth.ExpiresAt) {
				return model.ErrUnauthorized
			}
			if refreshFailed && selector.Now().Before(refreshAt) {
				continue
			}
			check, done := context.WithTimeout(ctx, 8*time.Second)
			e = selector.Recover(check)
			done()
			c.set(gen, func(s *Status) { s.Control = selector.Current().Kind; s.ControlCandidate = selector.Current().ID })
			if e != nil {
				c.set(gen, func(s *Status) { s.State = "recovering"; s.Error = e.Error() })
				continue
			}
			if auth.ExpiresAt.Sub(selector.Now()) < 2*time.Minute && auth.RefreshToken != "" && !selector.Now().Before(refreshAt) {
				var renewed identity.Result
				if renewed, e = remote.Refresh(ctx, auth.RefreshToken); e != nil {
					if terminalControlError(e) {
						return e
					}
					delay := 5 * time.Second
					var failure *controlError
					if errors.As(e, &failure) {
						delay = max(delay, failure.retryAfter)
					}
					refreshAt = selector.Now().Add(delay)
					refreshFailed = true
					c.set(gen, func(s *Status) { s.State = "recovering"; s.Error = "authentication_refresh_failed" })
					continue
				}
				refreshAt = nextRefresh(selector.Now(), auth.ExpiresAt, renewed.ExpiresAt)
				refreshFailed = false
				needsRestore = needsRestore || renewed.IDToken != auth.IDToken
				auth = renewed
			}
			// A connected transport alone does not confirm that the new token
			// and the lease's route selection were both applied.
			if needsRestore {
				if err := restoreEngine(auth.IDToken); err != nil {
					c.set(gen, func(s *Status) { s.State = "recovering"; s.Error = err.Error() })
					continue
				}
				needsRestore = false
			}
			// An offline peer cannot renew. Recover first and wait for the next
			// observed connected state before asking the server to verify it.
			stateCtx, done := context.WithTimeout(ctx, min(5*time.Second, lease.ExpiresAt.Sub(selector.Now())))
			ds, de := c.Engine.Status(stateCtx, engineProfile())
			done()
			if de != nil || !strings.EqualFold(ds.State, "connected") {
				c.set(gen, func(s *Status) { s.State = "recovering"; s.Error = "engine_recovering" })
				if err := restoreEngine(auth.IDToken); err != nil {
					needsRestore = true
					c.set(gen, func(s *Status) { s.Error = err.Error() })
				}
				continue
			}
			if !selector.Now().Before(lease.ExpiresAt) {
				return errors.New("lease_expired")
			}
			if time.Since(lastRenew) >= 30*time.Second || lease.ExpiresAt.Sub(selector.Now()) < 40*time.Second {
				var next model.Lease
				e = remote.Call(ctx, "POST", "/netgo/v2/sessions/"+lease.ID+"/renew", map[string]any{"Generation": gen}, &next, "")
				if e != nil {
					if terminalControlError(e) {
						return e
					}
					c.set(gen, func(s *Status) { s.State = "recovering"; s.Error = e.Error() })
					continue
				}
				lastRenew = time.Now()
				if e = install(ctx, next); e != nil {
					return e
				}
			}
			c.set(gen, func(s *Status) {
				s.Lease = lease
				s.Data = ds
				s.Error = ""
				// Remote-only accounts establish their peer path after choosing a host.
				if len(lease.Resources) > 0 && ds.Path == "negotiating" {
					s.State = "negotiating"
				} else {
					s.State = "connected"
				}
			})
		}
	}
}
