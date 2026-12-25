package mobile

import (
	"context"
	"errors"
	"sync"
	"time"

	"netgo/internal/model"
	"netgo/internal/site"
)

// Each SDK invocation owns its listener. Late callbacks cannot wake a later run.
type engineRun struct {
	mu          sync.Mutex
	ready, done chan struct{}
	connected   bool
	failure     error
	configure   func()
}

func newEngineRun(configure func()) *engineRun {
	return &engineRun{ready: make(chan struct{}), done: make(chan struct{}), configure: configure}
}

func (r *engineRun) ended() bool {
	if r == nil {
		return true
	}
	select {
	case <-r.done:
		return true
	default:
		return false
	}
}

func (r *engineRun) finish(err error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.connected = false
	if r.failure == nil {
		r.failure = errors.New("network_engine_stopped")
		if err != nil {
			r.failure = errors.New("network_engine_failed")
		}
	}
	close(r.done)
}

func (r *engineRun) interfaceFailed(stop func()) {
	r.mu.Lock()
	if r.failure != nil {
		r.mu.Unlock()
		return
	}
	r.failure = errors.New("network_interface_failed")
	if !r.connected {
		close(r.ready)
	}
	r.connected = false
	r.mu.Unlock()
	stop()
}

func (r *engineRun) stop(ctx context.Context, request func()) error {
	if r.ended() {
		return nil
	}
	// The SDK registers its cancel function inside Run. Cancellation can
	// arrive earlier when the user leaves the screen during startup.
	tick := time.NewTicker(100 * time.Millisecond)
	defer tick.Stop()
	for {
		request()
		select {
		case <-r.done:
			return nil
		case <-ctx.Done():
			return errors.New("network_cleanup_timeout")
		case <-tick.C:
		}
	}
}

func (r *engineRun) online() bool {
	if r == nil {
		return false
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.connected
}

func (r *engineRun) wait(ctx context.Context) error {
	if r == nil {
		return errors.New("network_not_ready")
	}
	for {
		if err := ctx.Err(); err != nil {
			return err
		}
		r.mu.Lock()
		connected, failure, ready := r.connected, r.failure, r.ready
		r.mu.Unlock()
		if failure != nil || connected {
			return failure
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-r.done:
		case <-ready:
		}
	}
}

func (r *engineRun) OnConnected() {
	r.mu.Lock()
	if r.connected || r.failure != nil {
		r.mu.Unlock()
		return
	}
	r.connected = true
	close(r.ready)
	r.mu.Unlock()
	if r.configure != nil {
		r.configure()
	}
}

func (r *engineRun) OnDisconnected() {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.connected {
		r.ready = make(chan struct{})
		r.connected = false
	}
}
func (r *engineRun) OnConnecting()    { r.OnDisconnected() }
func (r *engineRun) OnDisconnecting() { r.OnDisconnected() }

// The notifier supplies FQDN and address, not IPv4 and IPv6 CIDRs.
// Only SetInterfaceIP and SetInterfaceIPv6 own the tunnel addresses.
func (*engineRun) OnAddressChanged(string, string) {}
func (*engineRun) OnPeersListChanged(int)          {}
func (*engineRun) OnStateChanged(int)              {}

type engineState struct {
	run *engineRun
	mu  sync.Mutex
}

func (s *engineState) currentRun() *engineRun {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.run
}
func (s *engineState) WaitConnected(ctx context.Context, _ site.Profile) error {
	return s.currentRun().wait(ctx)
}

type routeOption struct {
	id, cidr string
	selected bool
}

// A nil snapshot means the SDK is still starting. A non-nil empty snapshot
// is authoritative, including for accounts without any network resources.
func (r *engineRun) selectRoutes(ctx context.Context, resources []model.Resource,
	snapshot func() ([]routeOption, error), enable, disable func(string) error) error {
	wanted := make(map[string]bool, len(resources))
	for _, resource := range resources {
		wanted[resource.CIDR] = true
	}
	for {
		if err := r.wait(ctx); err != nil {
			return err
		}
		routes, err := snapshot()
		if err != nil {
			return err
		}
		missing := len(wanted)
		for cidr := range wanted {
			wanted[cidr] = false
		}
		for _, route := range routes {
			if seen, ok := wanted[route.cidr]; ok && !seen {
				wanted[route.cidr] = true
				missing--
			}
		}
		if routes != nil && missing == 0 {
			for _, route := range routes {
				if err := ctx.Err(); err != nil {
					return err
				}
				if route.selected == wanted[route.cidr] {
					continue
				}
				change := disable
				if wanted[route.cidr] {
					change = enable
				}
				if err := change(route.id); err != nil {
					return err
				}
			}
			// Route updates and the final interface configuration can both
			// report a failure through the SDK listener during this call.
			if r.configure != nil && r.online() {
				r.configure()
			}
			return r.wait(ctx)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-r.done:
			return r.wait(ctx)
		case <-time.After(200 * time.Millisecond):
		}
	}
}
