package client

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"sync"
	"time"
)

type Engine interface {
	Prepare(context.Context, site.Profile) (string, error)
	Login(context.Context, site.Profile, string) error
	Up(context.Context, site.Profile) error
	Down(context.Context) error
	Status(context.Context, site.Profile) (netbird.DataStatus, error)
	Routes(context.Context, []model.Resource) error
	WaitConnected(context.Context, site.Profile) error
}
type DeviceVault interface {
	Read(string) ([]byte, error)
	Write(string, []byte) error
}
type Controller struct {
	// Lock order: op (public operations), loginMu (vault/fences), mu
	// (in-memory state). The worker never needs op; never wait for it with loginMu held.
	mu               sync.Mutex
	op               sync.Mutex
	loginMu          sync.Mutex
	Root             string
	Vault            DeviceVault
	Engine           Engine
	status           Status
	cancel           context.CancelFunc
	done             chan struct{}
	cleanupFailed    bool
	remote           *remoteConnection
	remember         bool
	loginFloor       uint64 // only a newer verified login may resume unattended access
	profilesRevision uint64
}

func (c *Controller) Import(p site.Profile) error {
	return c.importProfile(p, false)
}

// ImportTrusted is only used after an explicit local user confirms a new host/CA.
// Automatic updates continue to use CheckProfileUpdate.
func (c *Controller) ImportTrusted(p site.Profile) error { return c.importProfile(p, true) }
func (c *Controller) importProfile(p site.Profile, replaceTrust bool) error {
	c.op.Lock()
	defer c.op.Unlock()
	if e := p.Validate(); e != nil {
		return e
	}
	if c.Status().State != "disconnected" && c.Status().State != "failed" {
		return errors.New("disconnect before importing site")
	}
	c.mu.Lock()
	failedCleanup := c.cleanupFailed
	c.mu.Unlock()
	if failedCleanup {
		return errors.New("engine_cleanup_failed")
	}
	if e := os.MkdirAll(c.Root, 0700); e != nil {
		return e
	}
	path := filepath.Join(c.Root, p.ID+".json")
	if old, e := os.ReadFile(path); e == nil {
		var prev site.Profile
		if json.Unmarshal(old, &prev) != nil {
			return errors.New("site trust changed; create a new site ID")
		}
		if e := site.CheckProfileUpdate(prev, p); e != nil {
			if !replaceTrust || prev.Protocol != p.Protocol || prev.ID != p.ID || p.ConfigRevision <= prev.ConfigRevision {
				return e
			}
		}
	} else if !os.IsNotExist(e) {
		return e
	}
	return c.saveProfile(p)
}
func (c *Controller) Profiles() ([]site.Profile, error) {
	files, e := filepath.Glob(filepath.Join(c.Root, "*.json"))
	if e != nil {
		return nil, e
	}
	out := []site.Profile{}
	for _, p := range files {
		b, e := os.ReadFile(p)
		if e != nil {
			return nil, e
		}
		var v site.Profile
		if json.Unmarshal(b, &v) == nil && v.Validate() == nil {
			out = append(out, v)
		}
	}
	return out, nil
}
func (c *Controller) Disconnect() error { c.op.Lock(); defer c.op.Unlock(); return c.disconnect() }
func (c *Controller) disconnect() error {
	return c.disconnectWithin(25 * time.Second)
}

func (c *Controller) disconnectWithin(timeout time.Duration) error {
	c.loginMu.Lock()
	c.mu.Lock()
	cancel, done := c.cancel, c.done
	c.status.Generation++
	c.status.reset("disconnecting", "")
	c.remote = nil
	c.mu.Unlock()
	c.loginMu.Unlock()
	if cancel != nil {
		cancel()
	}
	if done != nil {
		select {
		case <-done:
		case <-time.After(timeout):
			c.mu.Lock()
			c.cleanupFailed = true
			c.status.State = "failed"
			c.status.Error = "engine_cleanup_failed"
			c.mu.Unlock()
			return errors.New("previous connection cleanup timed out")
		}
	}
	ctx, stop := context.WithTimeout(context.Background(), 5*time.Second)
	defer stop()
	err := c.Engine.Down(ctx)
	c.mu.Lock()
	defer c.mu.Unlock()
	// Retain the worker fence across retries until deferred cleanup finishes.
	c.cancel = nil
	c.done = nil
	c.cleanupFailed = err != nil
	c.status.State = "disconnected"
	if err != nil {
		c.status.State = "failed"
		c.status.Error = "engine_cleanup_failed"
	}
	return err
}
func (c *Controller) ConnectMode(id, alias, password string, replace, internet bool) error {
	return c.connectMode(id, alias, password, replace, internet, false)
}
func (c *Controller) connectMode(id, alias, password string, replace, internet, remember bool) error {
	c.op.Lock()
	defer c.op.Unlock()
	return c.connectLocked(unattendedLogin{Site: id, Alias: alias, Password: password, Internet: internet}, replace, remember)
}

// A restore always carries the verified trust identity. Validate the very same
// snapshot that is handed to the worker, before stopping any current engine.
func (c *Controller) connectLocked(login unattendedLogin, replace, remember bool) error {
	id, internet := login.Site, login.Internet
	if !site.ValidID(id) {
		return errors.New("invalid site")
	}
	if login.Profile == "" {
		c.loginMu.Lock()
		c.loginFloor = c.Status().Generation + 1
		c.loginMu.Unlock()
	}
	b, e := os.ReadFile(filepath.Join(c.Root, id+".json"))
	if e != nil {
		return e
	}
	var p site.Profile
	e = site.Decode(bytes.NewReader(b), &p)
	if e == nil && p.ID != id {
		e = errors.New("site_identity_mismatch")
	}
	if e == nil {
		e = p.Validate()
	}
	if login.Profile != "" && (e != nil || site.TrustIdentity(p) != login.Profile) {
		return errors.New("unattended_trust_changed")
	}
	if e != nil {
		return e
	}
	if e = c.disconnect(); e != nil {
		return e
	}
	// op serializes attempts and disconnect drained the previous worker.
	gen, e := nextGeneration(c.Root, c.Status().Generation)
	if e != nil {
		return e
	}
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	c.mu.Lock()
	c.status = Status{Generation: gen, State: "probing", SiteID: id, Internet: internet}
	c.cancel = cancel
	c.remember = remember
	c.done = done
	c.mu.Unlock()
	go func() {
		defer close(done)
		e := c.run(ctx, gen, p, login.Alias, &login.Password, replace, internet)
		login.Password = ""
		c.finish(gen, e, ctx.Err() != nil)
	}()
	return nil
}
