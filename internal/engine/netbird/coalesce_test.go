package netbird

import (
	"context"
	"net/http"
	"net/http/httptest"
	"netgo/internal/model"
	"netgo/internal/store"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestEnsureCoalescesOnlyUnchangedPeersAndApplyRepairsDrift(t *testing.T) {
	db, e := store.Open(":memory:")
	if e != nil {
		t.Fatal(e)
	}
	defer db.Close()
	var changed atomic.Bool
	var policyCalls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/peers" {
			if changed.Load() {
				w.Write([]byte(`[{"id":"new","user_id":"u"}]`))
			} else {
				w.Write([]byte("[]"))
			}
			return
		}
		policyCalls.Add(1)
		w.WriteHeader(503)
	}))
	defer server.Close()
	r := Reconciler{Store: db, Management: &Management{URL: server.URL, Client: server.Client()}, lastSuccess: time.Now(), lastPeers: model.Hash("[]")}
	if e = r.Ensure(context.Background()); e != nil || policyCalls.Load() != 0 {
		t.Fatal("duplicate sync", e)
	}
	if e = r.Apply(context.Background()); e == nil || policyCalls.Load() != 1 {
		t.Fatal("periodic drift check was skipped", e)
	}
	_ = db.Update(func(st *model.State) error { st.LastError = ""; return nil })
	changed.Store(true)
	if e = r.Ensure(context.Background()); e == nil || policyCalls.Load() != 2 {
		t.Fatal("new peer was hidden by policy revision cache", e)
	}
}

// Signalling at Lock's context check makes the queued request timestamp precede
// the completed peer read without a scheduling-dependent sleep.
type waitingContext struct {
	context.Context
	waiting chan struct{}
	once    sync.Once
}

func (c *waitingContext) Err() error { c.once.Do(func() { close(c.waiting) }); return c.Context.Err() }
func TestEnsureSharesOnlyPeerReadsStartedAfterQueuedRequest(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var reads atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		reads.Add(1)
		if req.URL.Path == "/api/peers" {
			w.Write([]byte("[]"))
			return
		}
		w.WriteHeader(503)
	}))
	defer server.Close()
	r := Reconciler{Store: db, Management: &Management{URL: server.URL, Client: server.Client()}, lastPeers: model.Hash("[]")}
	if err = r.mu.Lock(context.Background()); err != nil {
		t.Fatal(err)
	}
	ctx := &waitingContext{Context: context.Background(), waiting: make(chan struct{})}
	done := make(chan error, 1)
	go func() { done <- r.Ensure(ctx) }()
	<-ctx.waiting
	r.lastPeersRead = time.Now().Add(time.Nanosecond)
	r.lastSuccess = time.Now()
	r.mu.Unlock()
	if err = <-done; err != nil || reads.Load() != 0 {
		t.Fatal("queued request repeated completed peer read", err, reads.Load())
	}
	r.lastPeersRead = time.Now().Add(-time.Second)
	if err = r.Ensure(context.Background()); err != nil || reads.Load() != 1 {
		t.Fatal("new request did not inspect peer changes", err, reads.Load())
	}
	if err = db.Update(func(st *model.State) error { st.LastError = "retry"; return nil }); err != nil {
		t.Fatal(err)
	}
	if err = r.Ensure(context.Background()); err == nil || reads.Load() != 3 {
		t.Fatal("failed policy state was cached", err, reads.Load())
	}
}
