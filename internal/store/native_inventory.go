package store

import (
	"context"
	"errors"
	"netgo/internal/model"
)

type NativeInventory struct {
	State      model.State
	Hosts      map[string]bool
	NextAfter  string
	Generation uint64
}

// Hosts, live dependencies and generation watermark share one SQL snapshot.
func (s *Store) RemoteInventory(ctx context.Context, c model.Credential, after string) (NativeInventory, error) {
	return s.remoteInventory(ctx, c, after, "")
}

// Target lookup never enumerates preceding pages.
func (s *Store) RemoteInventoryTarget(ctx context.Context, c model.Credential, host string) (NativeInventory, error) {
	if host == "" {
		return NativeInventory{}, errors.New("invalid_remote_page")
	}
	return s.remoteInventory(ctx, c, "", host)
}

func (s *Store) remoteInventory(ctx context.Context, c model.Credential, after, host string) (NativeInventory, error) {
	if !validSearch(after, "") || !validSearch(host, "") {
		return NativeInventory{}, errors.New("invalid_remote_page")
	}
	tx, err := s.reader.BeginTx(ctx, nil)
	if err != nil {
		return NativeInventory{}, err
	}
	defer tx.Rollback()
	out, err := inventoryState(ctx, tx, c, after, host)
	if err != nil {
		return out, err
	}
	err = tx.QueryRowContext(ctx, remoteGenerationSQL, c.DeviceID).Scan(&out.Generation)
	if err != nil {
		return out, err
	}
	return out, tx.Commit()
}
