package accounts

import (
	"context"
	"errors"
	"netgo/internal/model"
	"slices"
)

var errAuthorityEdit = errors.New("account authority edit requires full dependencies")

func validateEdit(old, u model.User) error {
	if old.ID == "" || old.ID != u.ID || old.Email != u.Email {
		return model.ErrNotFound
	}
	if u.Alias != old.Alias {
		return errors.New("alias_immutable")
	}
	if old.DeletePending || u.DeletePending {
		return model.ErrAccountConflict
	}
	if u.EditRevision != old.EditRevision {
		return model.ErrEditConflict
	}
	return nil
}

func (s *Service) updateMetadata(ctx context.Context, u model.User) (model.User, bool, error) {
	saved, err := s.Store.UserMetadataUpdate(ctx, u.ID, u.Name, func(old model.User) error {
		if err := validateEdit(old, u); err != nil {
			return err
		}
		slices.Sort(old.Resources)
		if !sameAccess(old, u) {
			return errAuthorityEdit
		}
		return nil
	})
	if errors.Is(err, errAuthorityEdit) {
		return u, false, nil
	}
	return saved, true, err
}
