package store

import (
	"context"
	"database/sql"
	"errors"
	"netgo/internal/model"
	"path/filepath"
	"testing"
	"time"
)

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
		return &pendingWrite{ctx: ctx, apply: func(tx *sql.Tx) error {
			if _, err := tx.Exec("INSERT INTO ticket_nonces(id,expires_ms) VALUES(?,?)", model.Hash(key), 42); err != nil {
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
	err = s.groupWrite(ctx, func(*sql.Tx) error { t.Error("queued callback ran"); return nil })
	<-s.writer
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	if err = s.groupWrite(t.Context(), func(*sql.Tx) error { return nil }); err != nil {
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
		withdrawn <- s.groupWrite(ctx, func(*sql.Tx) error { t.Error("cancelled callback ran"); return nil })
	}()
	go func() { live <- s.groupWrite(t.Context(), func(*sql.Tx) error { return nil }) }()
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
