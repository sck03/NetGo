package store

import (
	"context"
	"database/sql"
	"netgo/internal/model"
)

// UserMetadataUpdate loads only the edited account and the committing admin.
// Its caller may change display metadata. Authority edits use VPNUserEdit.
func (s *Store) UserMetadataUpdate(ctx context.Context, id string, c model.Credential, fn func(*model.State) error) error {
	load := func(tx *sql.Tx) (model.State, error) {
		st, err := readContext(ctx, tx, 0)
		if err == nil {
			err = readIDs(ctx, tx, "users", st.Users, "id", []string{id, c.UserID})
		}
		if err == nil {
			err = readIDs(ctx, tx, "devices", st.Devices, "id", []string{c.DeviceID})
		}
		if err == nil {
			err = readIDs(ctx, tx, "credentials", st.Credentials, "id", []string{c.TokenHash})
		}
		return st, err
	}
	err := s.groupWrite(ctx, func(tx *sql.Tx) error { return applyUpdate(ctx, tx, load, fn) })
	if err == errUnchanged {
		return nil
	}
	return err
}
