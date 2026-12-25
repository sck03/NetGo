package accounts

import (
	"context"
	"errors"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"slices"
	"strings"
	"time"
)

// UpdateUserRequest is the full editable projection. Identity, cleanup and
// authentication state always come from the row inside the transaction.
type UpdateUserRequest struct {
	Name              string              `json:"name"`
	Role              string              `json:"role"`
	Disabled          bool                `json:"disabled"`
	ExpiresAt         time.Time           `json:"expires_at"`
	MaxDevices        int                 `json:"max_devices"`
	MaxSessions       int                 `json:"max_sessions"`
	MaxRemoteSessions int                 `json:"max_remote_sessions"`
	Resources         model.Array[string] `json:"resources"`
	EditRevision      uint64              `json:"edit_revision"`
}

func Editable(u model.User) UpdateUserRequest {
	return UpdateUserRequest{
		Name: u.Name, Role: u.Role, Disabled: u.Disabled, ExpiresAt: u.ExpiresAt,
		MaxDevices: u.MaxDevices, MaxSessions: u.MaxSessions, MaxRemoteSessions: u.MaxRemoteSessions,
		Resources: u.Resources, EditRevision: u.EditRevision,
	}
}

func (edit UpdateUserRequest) apply(u model.User) (model.User, error) {
	if u.ID == "" {
		return u, model.ErrNotFound
	}
	if u.DeletePending {
		return u, model.ErrAccountConflict
	}
	if edit.EditRevision != u.EditRevision {
		return u, model.ErrEditConflict
	}
	u.Name = edit.Name
	if u.Name == "" {
		u.Name = u.Alias
	}
	u.Role, u.Disabled, u.ExpiresAt = edit.Role, edit.Disabled, edit.ExpiresAt
	u.MaxDevices, u.MaxSessions, u.MaxRemoteSessions = edit.MaxDevices, edit.MaxSessions, edit.MaxRemoteSessions
	u.Resources = edit.Resources
	return u, nil
}

// Metadata is not authority. Keeping this comparison explicit prevents new
// display fields from accidentally revoking credentials and VPN sessions.
func sameAccess(a, b model.User) bool {
	return a.Role == b.Role && a.Disabled == b.Disabled && a.DeletePending == b.DeletePending &&
		a.ExpiresAt.Equal(b.ExpiresAt) && a.MaxDevices == b.MaxDevices &&
		a.MaxSessions == b.MaxSessions && a.MaxRemoteSessions == b.MaxRemoteSessions && slices.Equal(a.Resources, b.Resources)
}

func (s *Service) Update(ctx context.Context, id string, edit UpdateUserRequest) (model.User, error) {
	edit.Name = strings.TrimSpace(edit.Name)
	if len(edit.Name) > 256 {
		return model.User{}, errors.New("invalid_display_name")
	}
	if (edit.Role != "admin" && edit.Role != "user") || edit.MaxDevices < 1 || edit.MaxDevices > 100 ||
		edit.MaxSessions < 1 || edit.MaxSessions > 100 || edit.MaxRemoteSessions < 0 || edit.MaxRemoteSessions > 100 {
		return model.User{}, errors.New("invalid_user")
	}
	edit.Resources = slices.Clone(edit.Resources)
	slices.Sort(edit.Resources)
	edit.Resources = slices.Compact(edit.Resources)
	if saved, handled, err := s.updateMetadata(ctx, id, edit); handled || err != nil {
		return saved, err
	}
	var u model.User
	e := s.Sessions.EditUser(ctx, id, edit.Resources, func(st *model.State) error {
		if err := authorization.CheckAdmin(ctx, st); err != nil {
			return err
		}
		old := st.Users[id]
		var err error
		if u, err = edit.apply(old); err != nil {
			return err
		}
		for _, id := range u.Resources {
			if _, ok := st.Resources[id]; !ok {
				return errors.New("unknown_resource")
			}
		}
		old.Resources = slices.Clone(old.Resources)
		slices.Sort(old.Resources)
		if old.Role == "admin" && !permanentAdmin(u) {
			if e := protectAdmin(st, old); e != nil {
				return e
			}
		}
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
