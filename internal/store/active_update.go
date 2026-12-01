package store

import (
	"context"
	"database/sql"
	"netgo/internal/model"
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

// Admission needs all leases for the gateway, their owners, the active remote
// graph and the caller's resources/replay key. Inactive identities stay on disk.
func (s *Store) VPNAdmission(ctx context.Context, c model.Credential, key string, fn func(*model.State) error) error {
	return s.updateWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		st, err := readActive(ctx, tx, leases)
		if err == nil {
			err = remoteDependencies(ctx, tx, &st, c)
		}
		if err == nil {
			owners := make([]string, 0, len(st.Leases))
			for _, lease := range st.Leases {
				owners = append(owners, lease.UserID)
			}
			err = readIDs(ctx, tx, "users", st.Users, "id", owners)
		}
		if err == nil {
			err = readIDs(ctx, tx, "resources", st.Resources, "id", st.Users[c.UserID].Resources)
		}
		if err == nil {
			err = readRowsContext(ctx, tx, "operation_keys", st.Operations, "WHERE id=?", key)
		}
		return st, err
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
