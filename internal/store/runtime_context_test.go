package store

import (
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func TestRuntimeReadsCancelWithFileReaderPoolExhausted(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "runtime.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	var held []*sql.Conn
	defer func() {
		for _, conn := range held {
			conn.Close()
		}
	}()
	for range 4 {
		conn, err := s.reader.Conn(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		held = append(held, conn)
	}
	for name, read := range map[string]func(context.Context) error{
		"lease":         func(ctx context.Context) error { _, e := s.Lease(ctx, "l"); return e },
		"user":          func(ctx context.Context) error { _, e := s.User(ctx, "u"); return e },
		"device":        func(ctx context.Context) error { _, e := s.Device(ctx, "d"); return e },
		"alias":         func(ctx context.Context) error { _, e := s.UserByAlias(ctx, "alias"); return e },
		"policy status": func(ctx context.Context) error { _, _, _, e := s.PolicyStatus(ctx); return e },
		"policy":        func(ctx context.Context) error { _, e := s.PolicyView(ctx); return e },
		"sweep":         func(ctx context.Context) error { _, e := s.SessionCleanupDue(ctx, time.Now()); return e },
		"users":         func(ctx context.Context) error { _, e := s.PendingUsers(ctx, time.Now(), 16); return e },
		"devices":       func(ctx context.Context) error { _, e := s.PendingDevices(ctx, time.Now(), 16); return e },
		"cleanup":       func(ctx context.Context) error { _, e := s.AccountCleanup(ctx, "id"); return e },
		"cleanups":      func(ctx context.Context) error { _, e := s.PendingAccountCleanups(ctx, time.Now(), 16); return e },
	} {
		t.Run(name, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 20*time.Millisecond)
			defer cancel()
			if err := read(ctx); !errors.Is(err, context.DeadlineExceeded) {
				t.Fatal(err)
			}
		})
	}
}
