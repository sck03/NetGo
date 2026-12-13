package store

import (
	"context"
	"netgo/internal/model"
)

// UserMetadataUpdate loads only the edited account and the committing admin.
// Its caller may change display metadata. Authority edits use VPNUserEdit.
func (s *Store) UserMetadataUpdate(ctx context.Context, id string, c model.Credential, fn func(*model.State) error) error {
	load := func(tx *writeBatch) (model.State, error) { return tx.metadataState(ctx, id, c) }
	err := s.groupWrite(ctx, func(tx *writeBatch) error { return applyUpdate(ctx, tx, load, fn) })
	if err == errUnchanged {
		return nil
	}
	return err
}

// Keep absent rows absent, so the caller can distinguish a missing target
// from a revoked administrator. Read again after each preceding batch member.
func (b *writeBatch) metadataState(ctx context.Context, id string, c model.Credential) (model.State, error) {
	stmt, err := b.prepare(ctx, `SELECT m.revision,m.observed_revision,m.last_error,u.data,a.data,d.data,c.data
		FROM metadata m LEFT JOIN users u ON u.id=nullif(?,'') LEFT JOIN users a ON a.id=nullif(?,'')
		LEFT JOIN devices d ON d.id=nullif(?,'') LEFT JOIN credentials c ON c.id=nullif(?,'') WHERE m.id=1`)
	if err != nil {
		return model.State{}, err
	}
	st := model.NewState()
	var user, admin, device, credential []byte
	err = stmt.QueryRowContext(ctx, id, c.UserID, c.DeviceID, c.TokenHash).Scan(
		&st.Revision, &st.ObservedRevision, &st.LastError, &user, &admin, &device, &credential)
	if err == nil {
		err = decodeRow(st.Users, id, user)
	}
	if err == nil && id != c.UserID {
		err = decodeRow(st.Users, c.UserID, admin)
	}
	if err == nil {
		err = decodeRow(st.Devices, c.DeviceID, device)
	}
	if err == nil {
		err = decodeRow(st.Credentials, c.TokenHash, credential)
	}
	return st, err
}
