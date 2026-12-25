package store

import (
	"context"
	"encoding/json"
	"netgo/internal/model"
)

type AdminGrantRows struct {
	Caller    model.State
	Grants    []model.RemoteGrant
	Users     map[string]string
	NextAfter string
}

const grantRowsSQL = `SELECT g.data, coalesce(json_extract(u.data,'$.alias'),'')
	FROM remote_grants g JOIN users u ON u.id=g.user_id WHERE g.host_id=? AND `

const grantSeek = "g.id>? ORDER BY g.id LIMIT ?"

// A user filter reads the authoritative edit token even when that grant is not
// on the visible page. Both list and selection share the same snapshot contract.
func (s *Store) AdminGrantPage(ctx context.Context, c model.Credential, host, user, after string) (AdminGrantRows, error) {
	var out AdminGrantRows
	if host == "" || len(host) > 128 || len(user) > 128 || !validSearch(after, "") {
		return out, model.ErrNotFound
	}
	tx, err := s.reader.BeginTx(ctx, nil)
	if err != nil {
		return out, err
	}
	defer tx.Rollback()
	cred, owner, device, err := scanIdentity(tx.QueryRowContext(ctx, identitySQL+"c.id=?", c.TokenHash), false)
	if err != nil {
		return out, err
	}
	out.Caller = model.State{
		Credentials: map[string]model.Credential{cred.TokenHash: cred},
		Users:       map[string]model.User{owner.ID: owner},
		Devices:     map[string]model.Device{device.ID: device},
	}
	var exists bool
	if err = tx.QueryRowContext(ctx, "SELECT EXISTS(SELECT 1 FROM hosts WHERE id=?)", host).Scan(&exists); err != nil {
		return out, err
	}
	if !exists {
		return out, model.ErrNotFound
	}
	query, args := grantSeek, []any{host, after, adminPageSize + 1}
	if user != "" {
		query, args = "g.user_id=?", []any{host, user}
	}
	rows, err := tx.QueryContext(ctx, grantRowsSQL+query, args...)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	out.Users = make(map[string]string)
	for rows.Next() {
		if len(out.Grants) == adminPageSize {
			out.NextAfter = out.Grants[adminPageSize-1].ID
			break
		}
		var data []byte
		var alias string
		var grant model.RemoteGrant
		if err = rows.Scan(&data, &alias); err != nil {
			return out, err
		}
		if err = json.Unmarshal(data, &grant); err != nil {
			return out, err
		}
		out.Grants = append(out.Grants, grant)
		out.Users[grant.UserID] = alias
	}
	if err = rows.Err(); err != nil {
		return out, err
	}
	if err = rows.Close(); err != nil {
		return out, err
	}
	return out, tx.Commit()
}
