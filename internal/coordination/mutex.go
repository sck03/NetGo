package coordination

import (
	"context"
	"sync"
)

// Mutex serializes transactions involving external IO without forcing cancelled
// requests to wait for the current owner. Its zero value is ready for use.
type Mutex struct {
	once sync.Once
	held chan struct{}
}

func (m *Mutex) Lock(ctx context.Context) error {
	m.once.Do(func() { m.held = make(chan struct{}, 1) })
	if err := ctx.Err(); err != nil {
		return err
	}
	select {
	case m.held <- struct{}{}:
		if err := ctx.Err(); err != nil {
			m.Unlock()
			return err
		}
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (m *Mutex) Unlock() { <-m.held }
