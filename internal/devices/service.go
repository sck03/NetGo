// Package devices owns revocation and retryable upstream peer removal.
package devices

import (
	"context"
	"errors"
	"net/http"
	"net/url"
	"netgo/internal/authorization"
	"netgo/internal/cleanup"
	"netgo/internal/coordination"
	"netgo/internal/model"
	"netgo/internal/session"
	"netgo/internal/store"
	"time"
)

type Management interface {
	Request(context.Context, string, string, any, any) (http.Header, error)
}

type Service struct {
	work       coordination.InFlight
	Store      *store.Store
	Sessions   *session.Manager
	Management Management
	Now        func() time.Time
}

type Result = model.DeleteResult

func (s *Service) now() time.Time {
	if s.Now != nil {
		return s.Now()
	}
	return time.Now().UTC()
}

// Delete persists revocation before any upstream IO. The tombstone blocks new
// credentials and survives restarts until the remote peer is removed.
func (s *Service) Delete(ctx context.Context, id string) (Result, error) {
	var device model.Device
	err := s.Sessions.MutateDevice(ctx, id, func(st *model.State) error {
		if err := authorization.CheckAdmin(ctx, st); err != nil {
			return err
		}
		var ok bool
		device, ok = st.Devices[id]
		if !ok {
			return nil
		}
		if !device.DeletePending {
			// Fence already-authorized login transactions for this account without
			// invalidating the active credentials on its other devices.
			u := st.Users[device.UserID]
			if u.AuthRevision == ^uint64(0) {
				return errors.New("authentication revision exhausted")
			}
			u.AuthRevision++
			st.Users[device.UserID] = u
			st.Record(authorization.Actor(ctx), "device.delete.pending", id)
		}
		device.DeletePending = true
		st.Devices[id] = device
		for key, c := range st.Credentials {
			if c.DeviceID == id {
				delete(st.Credentials, key)
			}
		}
		return nil
	})
	if err != nil {
		return Result{}, err
	}
	if device.ID == "" {
		return Result{Deleted: true}, nil
	}
	if err = s.cleanup(ctx, device); err != nil {
		return Result{CleanupPending: true, CleanupBlocked: cleanup.Blocked(err)}, nil
	}
	return Result{Deleted: true}, nil
}

func (s *Service) remove(ctx context.Context, device model.Device) error {
	if device.PeerID != "" {
		if s.Management == nil {
			return errors.New("management unavailable")
		}
		_, err := s.Management.Request(ctx, "DELETE", "/peers/"+url.PathEscape(device.PeerID), nil, nil)
		var status interface{ HTTPStatus() int }
		if err != nil && (!errors.As(err, &status) || status.HTTPStatus() != http.StatusNotFound) {
			return err
		}
	}
	return s.Store.VPNUpdate(ctx, func(st *model.State) error {
		if current, ok := st.Devices[device.ID]; ok && current.DeletePending && current.PeerID == device.PeerID {
			delete(st.Devices, device.ID)
			st.Record("system", "device.delete", device.ID)
		}
		return nil
	})
}

// Retry is bounded so an unavailable management service cannot starve sweeps.
func (s *Service) Retry(ctx context.Context) error {
	items, err := s.Store.PendingDevices(ctx, s.now(), 16)
	if err != nil {
		return err
	}
	for _, d := range items {
		if ctx.Err() != nil {
			return errors.Join(err, ctx.Err())
		}
		if next := s.cleanup(ctx, d); !errors.Is(next, coordination.ErrBusy) {
			err = errors.Join(err, next)
		}
	}
	return err
}

func (s *Service) cleanup(ctx context.Context, d model.Device) error {
	release, ok := s.work.Try(d.ID)
	if !ok {
		return coordination.ErrBusy
	}
	defer release()
	// Read cleanup ownership independently, with a bound, so cancellation does
	// not bypass the durable retry bookkeeping below.
	lookup, stop := context.WithTimeout(context.Background(), 2*time.Second)
	current, err := s.Store.Device(lookup, d.ID)
	stop()
	if errors.Is(err, model.ErrNotFound) {
		return nil
	}
	if err != nil {
		return err
	}
	if !current.DeletePending || current.PeerID != d.PeerID {
		return nil
	}
	attempt, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	err = s.remove(attempt, d)
	if err == nil {
		return nil
	}
	// Persist backoff even when the caller cancelled the failed deletion.
	bookkeeping, stop := context.WithTimeout(context.Background(), 2*time.Second)
	defer stop()
	return errors.Join(err, s.Store.DeviceCleanupUpdate(bookkeeping, d.ID, func(st *model.State) error {
		if current, ok := st.Devices[d.ID]; ok && current.DeletePending && current.PeerID == d.PeerID {
			current.CleanupRetry.Failed(s.now())
			current.CleanupBlocked = cleanup.Blocked(err)
			st.Devices[d.ID] = current
		}
		return nil
	}))
}
