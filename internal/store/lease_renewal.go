package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"netgo/internal/model"
	"time"
)

// RenewalGate keeps an unchanged lease on the bounded refresh path. Returning
// false requests the current full membership under the same transaction fence.
type RenewalGate struct {
	Refresh func(next model.Lease, encodedBytes int) (bool, error)
	Apply   func([]model.Lease) error
}

// VPNRenew loads the requesting identity and resources. Neither external gate
// path may escape the write fence; an apply or commit failure rolls back the row.
func (s *Store) VPNRenew(ctx context.Context, c model.Credential, id string, clock func() time.Time, renew func(*model.State, time.Time) error, gate RenewalGate) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = lockWriter(ctx, tx); err != nil {
		return err
	}
	var lr, ur, dr, cr []byte
	// Authentication takes precedence even when revocation removed the lease too.
	err = tx.QueryRowContext(ctx, `SELECT c.data,l.data,u.data,d.data FROM credentials c
		LEFT JOIN vpn_leases l ON l.id=?
		LEFT JOIN users u ON u.id=l.user_id
		LEFT JOIN devices d ON d.id=l.device_id
		WHERE c.id=?`, id, c.TokenHash).Scan(&cr, &lr, &ur, &dr)
	if errors.Is(err, sql.ErrNoRows) {
		return model.ErrUnauthorized
	}
	if err != nil {
		return err
	}
	if lr == nil || ur == nil || dr == nil {
		return model.ErrForbidden
	}
	var lease model.Lease
	var user model.User
	var device model.Device
	var credential model.Credential
	for _, item := range []struct {
		raw   []byte
		value any
	}{{lr, &lease}, {ur, &user}, {dr, &device}, {cr, &credential}} {
		if err = json.Unmarshal(item.raw, item.value); err != nil {
			return err
		}
	}
	st := model.State{
		Schema: model.Schema, Leases: map[string]model.Lease{id: lease},
		Users: map[string]model.User{user.ID: user}, Devices: map[string]model.Device{device.ID: device},
		Credentials: map[string]model.Credential{c.TokenHash: credential},
		Resources:   make(map[string]model.Resource, len(user.Resources)),
	}
	if err = readIDs(ctx, tx, "resources", st.Resources, "id", user.Resources); err != nil {
		return err
	}
	// Read time after acquiring the writer and loading the current identity.
	if err = renew(&st, clock()); err != nil {
		return err
	}
	next, ok := st.Leases[id]
	identity := next
	identity.ExpiresAt, identity.Resources = lease.ExpiresAt, lease.Resources
	if !ok || len(st.Leases) != 1 || !identity.Equal(lease) {
		return model.ErrForbidden
	}
	raw, err := json.Marshal(next)
	if err != nil {
		return err
	}
	if _, err = tx.ExecContext(ctx, "UPDATE vpn_leases SET data=? WHERE id=?", string(raw), id); err != nil {
		return err
	}
	if gate.Refresh != nil {
		handled, err := gate.Refresh(next, len(raw))
		if err != nil {
			return err
		}
		if handled {
			return tx.Commit()
		}
	}
	leases, err := gateMembership(ctx, tx, clock())
	if err != nil {
		return err
	}
	if err = gate.Apply(leases); err != nil {
		return err
	}
	return tx.Commit()
}

// Expired memberships are excluded immediately; periodic sweep owns deletion
// and route reconciliation. Do not decode/clone every device, user or session.
func gateMembership(ctx context.Context, tx *sql.Tx, now time.Time) ([]model.Lease, error) {
	rows, err := tx.QueryContext(ctx, `SELECT l.data,json_extract(u.data,'$.expires_at') FROM vpn_leases l
		JOIN users u ON u.id=l.user_id
		JOIN devices d ON d.id=l.device_id
		WHERE json_extract(u.data,'$.disabled')=0 AND json_extract(u.data,'$.delete_pending')=0
		AND json_extract(d.data,'$.delete_pending')=0 AND json_extract(d.data,'$.user_id')=u.id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	leases := []model.Lease{}
	for rows.Next() {
		var raw []byte
		var expires string
		var lease model.Lease
		if err = rows.Scan(&raw, &expires); err != nil {
			return nil, err
		}
		until, err := time.Parse(time.RFC3339Nano, expires)
		if err != nil {
			return nil, err
		}
		if !until.IsZero() && !now.Before(until) {
			continue
		}
		if err = json.Unmarshal(raw, &lease); err != nil {
			return nil, err
		}
		if now.Before(lease.ExpiresAt) {
			leases = append(leases, lease)
		}
	}
	return leases, rows.Err()
}
