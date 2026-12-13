package store

import (
	"context"
	"database/sql"
	"sync/atomic"
	"time"
)

const (
	maxWriteBatch = 64
	minBurstSize  = 8
	slowWrite     = 20 * time.Millisecond
	maxBurstWait  = 8 * time.Millisecond
)

// Only short, independent writes participate.
type pendingWrite struct {
	ctx        context.Context
	apply      func(*writeBatch) error
	claimed    atomic.Bool
	done       chan struct{}
	err        error
	panicValue any
}

func (s *Store) groupWrite(ctx context.Context, apply func(*writeBatch) error) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if s.writes == nil {
		tx, err := s.db.BeginTx(ctx, nil)
		if err != nil {
			return err
		}
		defer tx.Rollback()
		if err = apply(&writeBatch{Tx: tx}); err != nil {
			return err
		}
		return tx.Commit()
	}
	w := &pendingWrite{ctx: ctx, apply: apply, done: make(chan struct{})}
	select {
	case s.writes <- w:
	case <-ctx.Done():
		return ctx.Err()
	}
	select {
	case s.writer <- struct{}{}:
		go s.runWriter()
	default:
	}
	select {
	case <-w.done:
	case <-ctx.Done():
		if w.claimed.CompareAndSwap(false, true) {
			return ctx.Err()
		}
		// Once claimed, the callback owns the caller's output until done.
		<-w.done
	}
	if w.panicValue != nil {
		panic(w.panicValue)
	}
	return w.err
}

func (s *Store) runWriter() {
	for {
		for len(s.writes) > 0 {
			s.drainWrites()
		}
		<-s.writer
		// A producer may have queued work just before the token was released.
		if len(s.writes) == 0 {
			return
		}
		select {
		case s.writer <- struct{}{}:
		default:
			return
		}
	}
}

func (s *Store) drainWrites() {
	var batch [maxWriteBatch]*pendingWrite
	// A slow commit wakes a burst of callers. Give their follow-up writes
	// one short window from the last commit, outside the database lock.
	// Don't wait on a cold start, a fast writer or a full queue.
	if len(s.writes) < maxWriteBatch && !s.collectUntil.IsZero() {
		time.Sleep(time.Until(s.collectUntil))
	}
	s.collectUntil = time.Time{}
	group := batch[:0]
	for n := min(len(s.writes), len(batch)); n > 0; n-- {
		w := <-s.writes
		if !w.claimed.Load() {
			group = append(group, w)
		}
	}
	if len(group) == 0 {
		return
	}
	start := time.Now()
	err := s.commitGroup(group)
	if len(group) >= minBurstSize && err == nil && time.Since(start) > slowWrite {
		s.collectUntil = time.Now().Add(maxBurstWait)
	}
	for _, w := range group {
		if err != nil {
			w.err = err
		}
		close(w.done)
	}
}

func (s *Store) commitGroup(group []*pendingWrite) error {
	if len(group) == 1 {
		w := group[0]
		if !w.claimed.CompareAndSwap(false, true) {
			return nil
		}
		tx, err := s.db.BeginTx(w.ctx, nil)
		if err != nil {
			return err
		}
		defer tx.Rollback()
		w.run(&writeBatch{Tx: tx})
		if w.err != nil || w.panicValue != nil {
			return w.err
		}
		return tx.Commit()
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	batch := &writeBatch{Tx: tx, statements: make(map[string]*sql.Stmt)}
	for _, w := range group {
		// A request can still withdraw while the pool or another member is
		// busy. Claim just before accessing state owned by its caller.
		if !w.claimed.CompareAndSwap(false, true) {
			continue
		}
		if w.err = w.ctx.Err(); w.err != nil {
			continue
		}
		if _, err = batch.ExecContext(ctx, "SAVEPOINT request"); err != nil {
			return err
		}
		w.run(batch)
		if w.err != nil || w.panicValue != nil {
			if _, err = tx.ExecContext(ctx, "ROLLBACK TO request"); err != nil {
				return err
			}
		}
		if _, err = batch.ExecContext(ctx, "RELEASE request"); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (w *pendingWrite) run(tx *writeBatch) {
	defer func() { w.panicValue = recover() }()
	w.err = w.apply(tx)
	if w.err == nil {
		w.err = w.ctx.Err()
	}
}
