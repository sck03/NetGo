package client

import (
	"context"
	"errors"
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
	"testing"
)

func connectedStatus() Status {
	return Status{Generation: 7, State: "connected", SiteID: "site", Internet: true,
		Control: "direct", ControlCandidate: "lan", Data: netbird.DataStatus{State: "connected", IP: "100.64.0.2"},
		Lease: model.Lease{ID: "lease", Resources: []model.Resource{{ID: "nas"}}}}
}

func assertInactive(t *testing.T, s Status, state string, generation uint64) {
	t.Helper()
	if s.State != state || s.Generation != generation || s.SiteID != "" || s.Control != "" || s.ControlCandidate != "" || s.Internet || s.RemoteReady || s.RemoteActive || s.Data != (netbird.DataStatus{}) || s.Lease.ID != "" || len(s.Lease.Resources) != 0 {
		t.Fatalf("inactive status retained connection data: %+v", s)
	}
}

func TestDisconnectClearsConnectionBeforeWorkerFinishes(t *testing.T) {
	done, cancelled := make(chan struct{}), make(chan struct{})
	c := &Controller{Engine: &cleanupEngine{}, status: connectedStatus(), profilesRevision: 3, done: done, cancel: func() { close(cancelled) }}
	result := make(chan error, 1)
	go func() { result <- c.Disconnect() }()
	<-cancelled
	assertInactive(t, c.Status(), "disconnecting", 8)
	close(done)
	if err := <-result; err != nil {
		t.Fatal(err)
	}
	assertInactive(t, c.Status(), "disconnected", 8)
	if c.Status().ProfilesRevision != 3 {
		t.Fatal("lost profile notification")
	}
}

func TestWorkerFinishClearsSnapshotAndFencesOldGeneration(t *testing.T) {
	for _, cancelled := range []bool{false, true} {
		c := &Controller{status: connectedStatus()}
		c.finish(7, errors.New("lease_expired"), cancelled)
		state := "failed"
		if cancelled {
			state = "disconnected"
		}
		assertInactive(t, c.Status(), state, 7)
		c.status = connectedStatus()
		c.finish(6, context.Canceled, true)
		if c.Status().Lease.ID != "lease" {
			t.Fatal("old worker cleared new connection")
		}
	}
	c := &Controller{status: connectedStatus(), cleanupFailed: true}
	c.finish(7, context.Canceled, true)
	if c.Status().Error != "engine_cleanup_failed" {
		t.Fatal("cancel hid failed cleanup")
	}
}
