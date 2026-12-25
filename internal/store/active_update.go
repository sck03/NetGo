package store

import (
	"context"
	"database/sql"
	"netgo/internal/model"
	"time"
)

// VPN and account/resource/device transitions load all live ownership dependencies.
// Closed history is independent of deleted identities; no transition needs to
// decode it or remote idempotency rows to revoke active access atomically.
func (s *Store) VPNUpdate(ctx context.Context, fn func(*model.State) error) error {
	return s.activeUpdate(ctx, allTables&^(remoteSessions|remoteOperations), fn)
}

// Mutations need live ownership, but never unrelated admission replay keys.
func (s *Store) VPNAccessUpdate(ctx context.Context, fn func(*model.State) error) error {
	return s.activeUpdate(ctx, allTables&^(operations|remoteSessions|remoteOperations), fn)
}

// Revoking one lease still replaces the complete live gateway graph, but needs
// no unrelated resources, inactive identities or admission replay history.
func (s *Store) VPNLeaseUpdate(ctx context.Context, c model.Credential, fn func(*model.State) error) error {
	return s.withGatewayGraph(ctx, c, func(*sql.Tx, *model.State) error { return nil }, fn)
}

// Admission needs all leases for the gateway, their owners, the active remote
// graph and the caller's resources/replay key. Inactive identities stay on disk.
func (s *Store) VPNAdmission(ctx context.Context, c model.Credential, key string, fn func(*model.State) error) error {
	return s.withGatewayGraph(ctx, c, func(tx *sql.Tx, st *model.State) error {
		if err := readIDs(ctx, tx, "resources", st.Resources, "id", st.Users[c.UserID].Resources); err != nil {
			return err
		}
		return readRowsContext(ctx, tx, "operation_keys", st.Operations, "WHERE id=?", key)
	}, fn)
}

// Gate replacement needs every lease owner. Remote policy needs the complete
// live session graph on both sides of the write. Add only mutation-specific rows.
func (s *Store) withGatewayGraph(ctx context.Context, c model.Credential, load func(*sql.Tx, *model.State) error, fn func(*model.State) error) error {
	return s.updateWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		st, err := readActive(ctx, tx, leases)
		if err != nil {
			return st, err
		}
		if err := remoteDependencies(ctx, tx, &st, c); err != nil {
			return st, err
		}
		owners := make([]string, 0, len(st.Leases))
		for _, lease := range st.Leases {
			if _, loaded := st.Users[lease.UserID]; !loaded {
				owners = append(owners, lease.UserID)
			}
		}
		if err := readIDs(ctx, tx, "users", st.Users, "id", owners); err != nil {
			return st, err
		}
		err = load(tx, &st)
		return st, err
	}, fn)
}

// VPNSweep loads expired rows using the expiry indexes. Admin devices need all
// their credentials so a second valid login prevents premature removal.
func (s *Store) VPNSweep(ctx context.Context, now time.Time, fn func(*model.State) error) error {
	return s.withGatewayGraph(ctx, model.Credential{}, func(tx *sql.Tx, st *model.State) error {
		const expired = "WHERE julianday(json_extract(data,'$.expires_at')) <= julianday(?)"
		const admins = "WHERE json_extract(data,'$.client_type')='admin'"
		cutoff := now.UTC().Format(time.RFC3339Nano)
		if err := readRowsContext(ctx, tx, "operation_keys", st.Operations, expired, cutoff); err != nil {
			return err
		}
		if err := readRowsContext(ctx, tx, "credentials", st.Credentials, expired, cutoff); err != nil {
			return err
		}
		if err := readRowsContext(ctx, tx, "devices", st.Devices, admins); err != nil {
			return err
		}
		return readRowsContext(ctx, tx, "credentials", st.Credentials, "WHERE device_id IN (SELECT id FROM devices "+admins+")")
	}, fn)
}

type ResourceChange uint8

const (
	ResourceEdit ResourceChange = iota
	ResourceDelete
)

func (s *Store) VPNResourceUpdate(ctx context.Context, c model.Credential, id string, change ResourceChange, fn func(*model.State) error) error {
	return s.withGatewayGraph(ctx, c, func(tx *sql.Tx, st *model.State) error {
		if err := readRowsContext(ctx, tx, "resources", st.Resources, "WHERE id=?", id); err != nil {
			return err
		}
		if change == ResourceDelete {
			// Deletion prunes assignments and advances offline owners' edit revisions.
			return readRowsContext(ctx, tx, "users", st.Users, `WHERE EXISTS (SELECT 1 FROM json_each(users.data,'$.resources') WHERE value=?)`, id)
		}
		return nil
	}, fn)
}

func (s *Store) VPNUserEdit(ctx context.Context, c model.Credential, id string, resources []string, fn func(*model.State) error) error {
	return s.withGatewayGraph(ctx, c, func(tx *sql.Tx, st *model.State) error {
		if err := readRowsContext(ctx, tx, "users", st.Users, "WHERE id=?", id); err != nil {
			return err
		}
		if st.Users[id].Role == "admin" {
			// The account service owns the permanent-administrator rule.
			if err := readRowsContext(ctx, tx, "users", st.Users, `WHERE json_extract(data,'$.role')='admin'`); err != nil {
				return err
			}
		}
		if err := readIDs(ctx, tx, "resources", st.Resources, "id", resources); err != nil {
			return err
		}
		return readRowsContext(ctx, tx, "credentials", st.Credentials, "WHERE user_id=?", id)
	}, fn)
}

func (s *Store) activeUpdate(ctx context.Context, tables scope, fn func(*model.State) error) error {
	return s.updateWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		return readActive(ctx, tx, tables)
	}, fn)
}

func readActive(ctx context.Context, tx *sql.Tx, tables scope) (model.State, error) {
	st, err := readContext(ctx, tx, tables)
	if err == nil {
		err = readRowsContext(ctx, tx, "remote_sessions", st.RemoteSessions, "WHERE state IN ('issued','active')")
	}
	return st, err
}
