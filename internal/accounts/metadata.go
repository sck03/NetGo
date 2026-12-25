package accounts

import (
	"context"
	"errors"
	"netgo/internal/model"
	"slices"
)

var errAuthorityEdit = errors.New("account authority edit requires full dependencies")

func (s *Service) updateMetadata(ctx context.Context, id string, edit UpdateUserRequest) (model.User, bool, error) {
	saved, err := s.Store.UserMetadataUpdate(ctx, id, edit.Name, func(old model.User) error {
		u, err := edit.apply(old)
		if err != nil {
			return err
		}
		slices.Sort(old.Resources)
		if !sameAccess(old, u) {
			return errAuthorityEdit
		}
		return nil
	})
	if errors.Is(err, errAuthorityEdit) {
		return model.User{}, false, nil
	}
	return saved, true, err
}
