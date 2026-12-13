// Package accounts coordinates administrative account changes and upstream IO.
package accounts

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
	"netgo/internal/site"
	"netgo/internal/store"
	"slices"
	"strings"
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
}
type NewUser struct{ Alias, Email, Name string }
type Created struct {
	User     model.User `json:"user"`
	Password string     `json:"initial_password"`
}

func unique(st *model.State, alias, email string) error {
	for _, u := range st.Users {
		if strings.EqualFold(u.Alias, alias) || strings.EqualFold(u.Email, email) {
			return model.ErrAccountConflict
		}
	}
	return nil
}
func protectAdmin(st *model.State, u model.User) error {
	if u.Role != "admin" {
		return nil
	}
	for _, other := range st.Users {
		if other.ID != u.ID && permanentAdmin(other) {
			return nil
		}
	}
	return errors.New("last_permanent_administrator")
}

func permanentAdmin(u model.User) bool {
	return u.Role == "admin" && !u.Disabled && !u.DeletePending && u.ExpiresAt.IsZero()
}

// Metadata is not authority. Keeping this comparison explicit prevents new
// display fields from accidentally revoking credentials and VPN sessions.
func sameAccess(a, b model.User) bool {
	return a.Role == b.Role && a.Disabled == b.Disabled && a.DeletePending == b.DeletePending &&
		a.ExpiresAt.Equal(b.ExpiresAt) && a.MaxDevices == b.MaxDevices &&
		a.MaxSessions == b.MaxSessions && a.MaxRemoteSessions == b.MaxRemoteSessions && slices.Equal(a.Resources, b.Resources)
}
func (s *Service) Update(ctx context.Context, u model.User) (model.User, error) {
	u.Name = strings.TrimSpace(u.Name)
	if u.Name == "" {
		u.Name = u.Alias
	}
	if len(u.Name) > 256 {
		return u, errors.New("invalid display name")
	}
	if !site.ValidID(u.Alias) || (u.Role != "admin" && u.Role != "user") || u.MaxDevices < 1 || u.MaxDevices > 100 || u.MaxSessions < 1 || u.MaxSessions > 100 || u.MaxRemoteSessions < 0 || u.MaxRemoteSessions > 100 {
		return u, errors.New("invalid user")
	}
	u.Resources = slices.Clone(u.Resources)
	slices.Sort(u.Resources)
	u.Resources = slices.Compact(u.Resources)
	if saved, handled, err := s.updateMetadata(ctx, u); handled || err != nil {
		return saved, err
	}
	e := s.Sessions.EditUser(ctx, u.ID, u.Resources, func(st *model.State) error {
		if err := authorization.CheckAdmin(ctx, st); err != nil {
			return err
		}
		old := st.Users[u.ID]
		if err := validateEdit(old, u); err != nil {
			return err
		}
		u.CleanupRetry = old.CleanupRetry
		for _, id := range u.Resources {
			if _, ok := st.Resources[id]; !ok {
				return errors.New("unknown resource")
			}
		}
		old.Resources = slices.Clone(old.Resources)
		slices.Sort(old.Resources)
		if old.Role == "admin" && !permanentAdmin(u) {
			if e := protectAdmin(st, old); e != nil {
				return e
			}
		}
		u.AuthRevision = old.AuthRevision
		if old.Equal(u) {
			return nil
		}
		if err := u.AdvanceEditRevision(); err != nil {
			return err
		}
		st.Users[u.ID] = u
		if !sameAccess(old, u) {
			if e := st.InvalidateUser(u.ID); e != nil {
				return e
			}
		}
		u = st.Users[u.ID]
		st.Record(authorization.Actor(ctx), "user.update", u.ID)
		return nil
	})
	return u, e
}
func (s *Service) Delete(ctx context.Context, id string, revision uint64) (model.DeleteResult, error) {
	if guard, ok := s.Management.(interface {
		CheckUserDeletion(context.Context, string) error
	}); ok {
		if err := guard.CheckUserDeletion(ctx, id); err != nil {
			return model.DeleteResult{}, err
		}
	}
	err := s.Sessions.MutateUser(ctx, id, func(st *model.State) error {
		if err := authorization.CheckAdmin(ctx, st); err != nil {
			return err
		}
		u, ok := st.Users[id]
		if !ok || u.EditRevision != revision {
			return model.ErrEditConflict
		}
		if u.DeletePending {
			return nil
		}
		if err := protectAdmin(st, u); err != nil {
			return err
		}
		u.Disabled = true
		u.DeletePending = true
		st.Users[id] = u
		if err := st.InvalidateUser(id); err != nil {
			return err
		}
		st.Record(authorization.Actor(ctx), "user.delete.pending", id)
		return nil
	})
	if err != nil {
		return model.DeleteResult{}, err
	}
	if err = s.cleanup(ctx, id); err != nil {
		return model.DeleteResult{CleanupPending: true, CleanupBlocked: cleanup.Blocked(err)}, nil
	}
	return model.DeleteResult{Deleted: true}, nil
}

func (s *Service) cleanup(ctx context.Context, id string) error {
	release, ok := s.work.Try("cleanup:" + id)
	if !ok {
		return coordination.ErrBusy
	}
	defer release()
	// Compensation must still record retry backoff after request cancellation.
	lookup, stop := context.WithTimeout(context.Background(), 2*time.Second)
	u, err := s.Store.User(lookup, id)
	stop()
	if errors.Is(err, model.ErrNotFound) {
		return nil
	}
	if err != nil {
		return err
	}
	if !u.DeletePending {
		return nil
	}
	attempt, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	if s.Management == nil {
		err = errors.New("management unavailable")
	} else {
		_, err = s.Management.Request(attempt, "DELETE", "/users/"+url.PathEscape(id), nil, nil)
		var status interface{ HTTPStatus() int }
		if errors.As(err, &status) && status.HTTPStatus() == http.StatusNotFound {
			err = nil
		}
	}
	if err == nil {
		err = s.Sessions.MutateUser(ctx, id, func(st *model.State) error {
			if u, ok := st.Users[id]; ok && u.DeletePending {
				delete(st.Users, id)
				st.Record("system", "user.delete", id)
			}
			return nil
		})
	}
	if err == nil {
		return nil
	}
	// Persist backoff even when the caller cancelled the failed deletion.
	bookkeeping, stop := context.WithTimeout(context.Background(), 2*time.Second)
	defer stop()
	return errors.Join(err, s.Store.UserCleanupUpdate(bookkeeping, id, func(st *model.State) error {
		if u, ok := st.Users[id]; ok && u.DeletePending {
			u.CleanupRetry.Failed(time.Now().UTC())
			u.CleanupBlocked = cleanup.Blocked(err)
			st.Users[id] = u
		}
		return nil
	}))
}

func (s *Service) Retry(ctx context.Context) error {
	creationErr := s.retryCreated(ctx)
	items, err := s.Store.PendingUsers(ctx, time.Now(), 16)
	if err != nil {
		return errors.Join(creationErr, err)
	}
	err = creationErr
	for _, u := range items {
		if ctx.Err() != nil {
			return errors.Join(err, ctx.Err())
		}
		if next := s.cleanup(ctx, u.ID); !errors.Is(next, coordination.ErrBusy) {
			err = errors.Join(err, next)
		}
	}
	return err
}
