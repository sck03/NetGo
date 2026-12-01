package accounts

import (
	"context"
	"errors"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"slices"
)

var errAuthorityEdit = errors.New("account authority edit requires full dependencies")

func validateEdit(ctx context.Context, st *model.State, u model.User) (model.User, error) {
	if err := authorization.CheckAdmin(ctx, st); err != nil {
		return model.User{}, err
	}
	old, ok := st.Users[u.ID]
	if !ok || old.Email != u.Email {
		return old, model.ErrNotFound
	}
	if u.Alias != old.Alias {
		return old, errors.New("alias_immutable")
	}
	if old.DeletePending || u.DeletePending {
		return old, model.ErrAccountConflict
	}
	if u.EditRevision != old.EditRevision {
		return old, model.ErrEditConflict
	}
	return old, nil
}

func (s *Service) updateMetadata(ctx context.Context, u model.User) (model.User, bool, error) {
	err := s.Store.UserMetadataUpdate(ctx, u.ID, authorization.Credential(ctx), func(st *model.State) error {
		old, err := validateEdit(ctx, st, u)
		if err != nil {
			return err
		}
		ordered := old
		ordered.Resources = slices.Clone(old.Resources)
		slices.Sort(ordered.Resources)
		if !sameAccess(ordered, u) {
			return errAuthorityEdit
		}
		name := u.Name
		u = old // Keep all server-owned metadata and authorization revisions.
		if u.Name == name {
			return nil
		}
		if u.EditRevision == ^uint64(0) {
			return model.ErrEditConflict
		}
		u.Name, u.EditRevision = name, u.EditRevision+1
		st.Users[u.ID] = u
		st.Record(authorization.Actor(ctx), "user.update", u.ID)
		return nil
	})
	if errors.Is(err, errAuthorityEdit) {
		return u, false, nil
	}
	return u, true, err
}
