package store

import (
	"context"
	"errors"
	"fmt"
	"netgo/internal/model"
	"path/filepath"
	"testing"
	"testing/synctest"
	"time"
)

func TestGroupWriteBurstCancellation(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		start := time.Now()
		s := &Store{writes: make(chan *pendingWrite, 1), writer: make(chan struct{}, 1), collectUntil: start.Add(maxBurstWait)}
		ctx, cancel := context.WithTimeout(t.Context(), maxBurstWait/2)
		defer cancel()
		err := s.groupWrite(ctx, func(*writeBatch) error { t.Error("withdrawn callback ran"); return nil })
		if !errors.Is(err, context.DeadlineExceeded) || time.Since(start) >= maxBurstWait {
			t.Fatal("cancellation waited for the batch", err)
		}
		time.Sleep(maxBurstWait)
		synctest.Wait()
		if len(s.writes) != 0 || len(s.writer) != 0 || !s.collectUntil.IsZero() {
			t.Fatal("writer did not retire after cancellation")
		}
	})
}

func TestGroupWriteBatchBoundary(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "boundary.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	calls := 0
	for range maxWriteBatch + 1 {
		s.writes <- &pendingWrite{ctx: t.Context(), done: make(chan struct{}), apply: func(*writeBatch) error { calls++; return nil }}
	}
	s.drainWrites()
	if calls != maxWriteBatch || len(s.writes) != 1 {
		t.Fatal(calls, len(s.writes))
	}
	s.drainWrites()
	if calls != maxWriteBatch+1 || len(s.writes) != 0 {
		t.Fatal(calls, len(s.writes))
	}
}

func TestGroupWriteConcurrentNonceCounts(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "concurrent.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	now := time.Now()
	const unique = 2*maxWriteBatch + 1
	results := make(chan error, 2*unique)
	for i := range 2 * unique {
		go func() {
			results <- s.ConsumeNonce(ctx, model.Hash(fmt.Sprint(i%unique)), now, now.Add(time.Minute))
		}()
	}
	accepted := 0
	for range 2 * unique {
		if err := <-results; err == nil {
			accepted++
		} else if !errors.Is(err, model.ErrUnauthorized) {
			t.Error(err)
		}
	}
	var count, rows int
	if err := s.reader.QueryRow("SELECT nonce_count,(SELECT count(*) FROM ticket_nonces) FROM metadata").Scan(&count, &rows); err != nil {
		t.Fatal(err)
	}
	if accepted != unique || count != unique || rows != unique {
		t.Fatalf("accepted=%d counter=%d rows=%d, want %d each", accepted, count, rows, unique)
	}
}

func TestGroupWriteSavepointsAndCommitFence(t *testing.T) {
	path := filepath.Join(t.TempDir(), "batch.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	fail := errors.New("rejected")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	item := func(key string, result func() error) *pendingWrite {
		return &pendingWrite{ctx: ctx, apply: func(tx *writeBatch) error {
			if _, err := tx.ExecContext(t.Context(), "INSERT INTO ticket_nonces(id,expires_ms) VALUES(?,?)", model.Hash(key), 42); err != nil {
				return err
			}
			return result()
		}}
	}
	a := item("rejected", func() error { return fail })
	b := item("panic", func() error { panic("stop") })
	c := item("cancelled", func() error { cancel(); return nil })
	d := item("committed", func() error { return nil })
	d.ctx = t.Context()
	if err := s.commitGroup([]*pendingWrite{a, b, c, d}); err != nil {
		t.Fatal(err)
	}
	if a.err != fail || b.panicValue != "stop" || !errors.Is(c.err, context.Canceled) || d.err != nil {
		t.Fatal(a.err, b.panicValue, c.err, d.err)
	}
	other, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer other.Close()
	var key string
	var count int
	if err := other.reader.QueryRow("SELECT count(*),min(id) FROM ticket_nonces").Scan(&count, &key); err != nil || count != 1 || key != model.Hash("committed") {
		t.Fatal(count, key, err)
	}
}

func TestGroupWriteQueueCancellation(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "queue.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	s.writer <- struct{}{}
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Millisecond)
	defer cancel()
	err = s.groupWrite(ctx, func(*writeBatch) error { t.Error("queued callback ran"); return nil })
	<-s.writer
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	if err = s.groupWrite(t.Context(), func(*writeBatch) error { return nil }); err != nil {
		t.Fatal(err)
	}
}

func TestGroupWriteCancelDuringPoolWait(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "wait.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	lock, err := s.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Rollback()
	s.writer <- struct{}{}
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	withdrawn, live := make(chan error, 1), make(chan error, 1)
	go func() {
		withdrawn <- s.groupWrite(ctx, func(*writeBatch) error { t.Error("cancelled callback ran"); return nil })
	}()
	go func() { live <- s.groupWrite(t.Context(), func(*writeBatch) error { return nil }) }()
	deadline := time.Now().Add(3 * time.Second)
	wait := func(ready func() bool) {
		for !ready() {
			if time.Now().After(deadline) {
				t.Fatal("writer did not reach expected state")
			}
			time.Sleep(time.Millisecond)
		}
	}
	wait(func() bool { return len(s.writes) == 2 })
	before := s.db.Stats().WaitCount
	go s.runWriter()
	wait(func() bool { return s.db.Stats().WaitCount > before })
	cancel()
	select {
	case err := <-withdrawn:
		if !errors.Is(err, context.Canceled) {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("cancelled caller waited for a sibling")
	}
	if err = lock.Rollback(); err != nil {
		t.Fatal(err)
	}
	if err := <-live; err != nil {
		t.Fatal(err)
	}
}
