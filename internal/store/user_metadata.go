package store

import (
	"context"
	"encoding/json"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"slices"
)

// UserMetadataUpdate can only rename the current row. Authority edits use VPNUserEdit.
func (s *Store) UserMetadataUpdate(ctx context.Context, id, name string, validate func(model.User) error) (model.User, error) {
	var saved model.User
	err := s.groupWrite(ctx, func(tx *writeBatch) error {
		var err error
		saved, err = tx.renameUser(ctx, id, name, validate)
		return err
	})
	if err != nil {
		return model.User{}, err
	}
	return saved, nil
}

func (b *writeBatch) renameUser(ctx context.Context, id, name string, validate func(model.User) error) (model.User, error) {
	if err := lockWriter(ctx, b); err != nil {
		return model.User{}, err
	}
	st, err := b.metadataState(ctx, id, authorization.Credential(ctx))
	if err != nil {
		return model.User{}, err
	}
	if err = authorization.CheckAdmin(ctx, &st); err != nil {
		return model.User{}, err
	}
	u, ok := st.Users[id]
	if !ok || u.ID != id {
		return model.User{}, model.ErrNotFound
	}
	// Validation may normalize the resource list. Keep the stored order intact.
	current := u
	current.Resources = slices.Clone(u.Resources)
	if err = validate(current); err != nil || u.Name == name {
		return u, err
	}
	if err = u.AdvanceEditRevision(); err != nil {
		return u, err
	}
	u.Name = name
	raw, err := json.Marshal(u)
	if err != nil {
		return u, err
	}
	result, err := b.ExecContext(ctx, "UPDATE users SET data=? WHERE id=?", string(raw), id)
	if err != nil {
		return u, err
	}
	if n, err := result.RowsAffected(); err != nil {
		return u, err
	} else if n != 1 {
		return u, model.ErrEditConflict
	}
	st.Record(authorization.Actor(ctx), "user.update", id)
	return u, appendAudit(ctx, b, st.Audit)
}

// Keep absent rows absent, so the caller can distinguish a missing target
// from a revoked administrator. Read again after each preceding batch member.
func (b *writeBatch) metadataState(ctx context.Context, id string, c model.Credential) (model.State, error) {
	stmt, err := b.prepare(ctx, `SELECT u.data,a.data,d.data,c.data
		FROM metadata m LEFT JOIN users u ON u.id=nullif(?,'') LEFT JOIN users a ON a.id=nullif(?,'')
		LEFT JOIN devices d ON d.id=nullif(?,'') LEFT JOIN credentials c ON c.id=nullif(?,'') WHERE m.id=1`)
	if err != nil {
		return model.State{}, err
	}
	st := model.State{Users: make(map[string]model.User), Devices: make(map[string]model.Device), Credentials: make(map[string]model.Credential)}
	var user, admin, device, credential []byte
	err = stmt.QueryRowContext(ctx, id, c.UserID, c.DeviceID, c.TokenHash).Scan(&user, &admin, &device, &credential)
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
