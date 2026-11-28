package coordination

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestMutexCancelsWaitAndRemainsUsable(t *testing.T) {
	var m Mutex
	if err := m.Lock(t.Context()); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Millisecond)
	defer cancel()
	if err := m.Lock(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	m.Unlock()
	if err := m.Lock(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal("cancelled owner acquired lock", err)
	}
	if err := m.Lock(t.Context()); err != nil {
		t.Fatal(err)
	}
	m.Unlock()
}
