package mobile

import (
	"context"
	"errors"
	"slices"
	"testing"
	"time"

	"netgo/internal/model"
)

func TestEngineRunLifecycle(t *testing.T) {
	r := newEngineRun(nil)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := r.wait(ctx); !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
	r.OnConnected()
	r.OnConnected()
	if err := r.wait(t.Context()); err != nil {
		t.Fatal(err)
	}
	r.OnConnecting()
	if r.online() {
		t.Fatal("reconnecting")
	}
	r.OnConnected()
	r.interfaceFailed(func() { r.finish(nil) })
	r.OnConnected()
	if err := r.wait(t.Context()); err == nil || err.Error() != "network_interface_failed" || r.online() {
		t.Fatal(err)
	}
}

func TestEngineRouteConfigurationFailure(t *testing.T) {
	run := newEngineRun(nil)
	run.OnConnected()
	run.configure = func() { run.interfaceFailed(func() { run.finish(nil) }) }
	err := run.selectRoutes(t.Context(), nil, func() ([]routeOption, error) {
		return []routeOption{}, nil
	}, nil, nil)
	if err == nil || err.Error() != "network_interface_failed" {
		t.Fatalf("route configuration failure was lost: %v", err)
	}
}

func TestEngineRouteSelection(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 2*time.Second)
	defer cancel()
	run := newEngineRun(nil)
	run.OnConnected()
	var writes []string
	enable := func(id string) error { writes = append(writes, "+"+id); return nil }
	disable := func(id string) error { writes = append(writes, "-"+id); return nil }
	calls := 0
	err := run.selectRoutes(ctx, nil, func() ([]routeOption, error) {
		calls++
		if calls == 1 {
			return nil, nil
		}
		return []routeOption{}, nil
	}, enable, disable)
	if err != nil || calls != 2 || len(writes) != 0 {
		t.Fatal(err, calls, writes)
	}
	wanted := []model.Resource{{CIDR: "10.1.0.0/16"}, {CIDR: "10.2.0.0/16"}}
	err = run.selectRoutes(ctx, wanted, func() ([]routeOption, error) {
		return []routeOption{{"a", wanted[0].CIDR, true}, {"b", wanted[1].CIDR, false}, {"c", "10.3.0.0/16", true}, {"d", "10.4.0.0/16", false}}, nil
	}, enable, disable)
	if err != nil || !slices.Equal(writes, []string{"+b", "-c"}) {
		t.Fatal(err, writes)
	}
}
