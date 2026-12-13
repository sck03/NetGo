// Package store owns the current model.Schema. There is intentionally no earlier-schema migration or
// dual-write path: a deployment must initialize a new database directory.
package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"netgo/internal/model"
	"os"
	"path/filepath"
	"strings"
	"time"

	_ "modernc.org/sqlite"
)

const applicationID = 0x4e474f32

var ErrSchema = fmt.Errorf("database_schema_incompatible: initialize a fresh schema-%d database", model.Schema)

type Store struct {
	// One writer connection serializes transactions and makes pool waits cancellable.
	db           *sql.DB
	reader       *sql.DB
	identityByID *sql.Stmt
	writes       chan *pendingWrite
	writer       chan struct{}
	collectUntil time.Time // Only accessed while holding the writer token.
}

func Open(path string) (*Store, error) {
	if path != ":memory:" {
		if e := os.MkdirAll(filepath.Dir(path), 0700); e != nil {
			return nil, e
		}
	}
	dsn := path
	if path != ":memory:" {
		absolute, err := filepath.Abs(path)
		if err != nil {
			return nil, err
		}
		uri := url.URL{Scheme: "file", Path: "/" + strings.TrimPrefix(filepath.ToSlash(absolute), "/")}
		query := url.Values{"_pragma": {"busy_timeout(5000)", "foreign_keys(ON)", "synchronous(FULL)"}}
		uri.RawQuery = query.Encode()
		dsn = uri.String()
	}
	db, e := sql.Open("sqlite", dsn)
	if e != nil {
		return nil, e
	}
	db.SetMaxOpenConns(1)
	s := &Store{db: db, reader: db}
	if e = s.initialize(); e != nil {
		db.Close()
		return nil, e
	}
	if path != ":memory:" {
		if e = os.Chmod(path, 0600); e != nil {
			db.Close()
			return nil, e
		}
		s.reader, e = sql.Open("sqlite", dsn+"&_pragma=query_only(ON)")
		if e != nil {
			db.Close()
			return nil, e
		}
		s.reader.SetMaxOpenConns(4)
		s.reader.SetMaxIdleConns(4)
		s.writes = make(chan *pendingWrite, 128)
		s.writer = make(chan struct{}, 1)
	}
	// Prepare the common read once per pool connection. Every execution still
	// reads current rows, including revocations committed by another process.
	s.identityByID, e = s.reader.Prepare(identitySQL + "c.id=?")
	if e != nil {
		s.Close()
		return nil, e
	}
	return s, nil
}

func (s *Store) initialize() error {
	// Inspect BEFORE changing journal mode or creating tables in an old database.
	var version, owner, count int
	if e := s.db.QueryRow("PRAGMA user_version").Scan(&version); e != nil {
		return e
	}
	if e := s.db.QueryRow("PRAGMA application_id").Scan(&owner); e != nil {
		return e
	}
	if e := s.db.QueryRow("SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'").Scan(&count); e != nil {
		return e
	}
	if (count != 0 && (version != model.Schema || owner != applicationID)) || (count == 0 && (version != 0 || owner != 0)) {
		return ErrSchema
	}
	for _, q := range []string{"PRAGMA busy_timeout=5000", "PRAGMA foreign_keys=ON", "PRAGMA journal_mode=WAL", "PRAGMA synchronous=FULL"} {
		if _, e := s.db.Exec(q); e != nil {
			return e
		}
	}
	if count == 0 {
		tx, e := s.db.Begin()
		if e != nil {
			return e
		}
		defer tx.Rollback()
		for _, q := range schema {
			if _, e = tx.Exec(q); e != nil {
				return e
			}
		}
		if e = tx.Commit(); e != nil {
			return e
		}
	}
	_, e := s.View()
	return e
}

func (s *Store) Close() error {
	if s.identityByID != nil {
		s.identityByID.Close()
	}
	if s.reader == s.db {
		return s.db.Close()
	}
	return errors.Join(s.reader.Close(), s.db.Close())
}

func (s *Store) View() (model.State, error) { return s.view(allTables) }

func (s *Store) view(tables scope) (model.State, error) {
	ctx := context.Background()
	return s.viewWithContext(ctx, func(tx *sql.Tx) (model.State, error) { return readContext(ctx, tx, tables) })
}

func (s *Store) viewWithContext(ctx context.Context, load func(*sql.Tx) (model.State, error)) (model.State, error) {
	tx, e := s.reader.BeginTx(ctx, nil)
	if e != nil {
		return model.State{}, e
	}
	defer tx.Rollback()
	st, e := load(tx)
	if e == nil {
		e = tx.Commit()
	}
	return st, e
}

func readRowsContext[T any](ctx context.Context, tx *sql.Tx, table string, target map[string]T, where string, args ...any) error {
	rows, e := tx.QueryContext(ctx, "SELECT id,data FROM "+table+" "+where, args...)
	if e != nil {
		return e
	}
	defer rows.Close()
	for rows.Next() {
		var id string
		var raw []byte
		if e = rows.Scan(&id, &raw); e != nil {
			return e
		}
		if e = decodeRow(target, id, raw); e != nil {
			return e
		}
	}
	return rows.Err()
}

// A NULL from an outer join means the requested entity does not exist.
func decodeRow[T any](dst map[string]T, id string, raw []byte) error {
	if raw == nil {
		return nil
	}
	var item T
	if err := json.Unmarshal(raw, &item); err != nil {
		return err
	}
	dst[id] = item
	return nil
}

func readContext(ctx context.Context, tx *sql.Tx, tables scope) (model.State, error) {
	st := model.NewState()
	e := tx.QueryRowContext(ctx, "SELECT revision,observed_revision,last_error FROM metadata WHERE id=1").Scan(&st.Revision, &st.ObservedRevision, &st.LastError)
	if e != nil {
		return st, e
	}
	for _, load := range []struct {
		table scope
		read  func() error
	}{
		{users, func() error { return readRowsContext(ctx, tx, "users", st.Users, "") }},
		{resources, func() error { return readRowsContext(ctx, tx, "resources", st.Resources, "") }},
		{devices, func() error { return readRowsContext(ctx, tx, "devices", st.Devices, "") }},
		{leases, func() error { return readRowsContext(ctx, tx, "vpn_leases", st.Leases, "") }},
		{credentials, func() error { return readRowsContext(ctx, tx, "credentials", st.Credentials, "") }},
		{operations, func() error { return readRowsContext(ctx, tx, "operation_keys", st.Operations, "") }},
		{hosts, func() error { return readRowsContext(ctx, tx, "hosts", st.Hosts, "") }},
		{grants, func() error { return readRowsContext(ctx, tx, "remote_grants", st.RemoteGrants, "") }},
		{remoteSessions, func() error { return readRowsContext(ctx, tx, "remote_sessions", st.RemoteSessions, "") }},
		{remoteOperations, func() error { return readRowsContext(ctx, tx, "remote_operations", st.RemoteOperations, "") }},
	} {
		if tables&load.table != 0 {
			if e = load.read(); e != nil {
				return st, e
			}
		}
	}
	return st, nil
}

// Save only changed rows; heartbeat/lease writes do not rewrite unrelated users,
// devices or the bounded audit log. Table names are compile-time constants.
func saveMap[T interface{ Equal(T) bool }](ctx context.Context, tx sqlWriter, table string, before, after map[string]T) error {
	for id := range before {
		if _, exists := after[id]; !exists {
			if _, e := tx.ExecContext(ctx, "DELETE FROM "+table+" WHERE id=?", id); e != nil {
				return e
			}
		}
	}
	for id, item := range after {
		if old, exists := before[id]; exists && old.Equal(item) {
			continue
		}
		raw, e := json.Marshal(item)
		if e != nil {
			return e
		}
		if _, e = tx.ExecContext(ctx, "INSERT INTO "+table+"(id,data) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data", id, string(raw)); e != nil {
			return fmt.Errorf("%s: %w", table, e)
		}
	}
	return nil
}

func (s *Store) Update(fn func(*model.State) error) error { return s.update(allTables, fn) }

func (s *Store) update(tables scope, fn func(*model.State) error) error {
	ctx := context.Background()
	return s.updateWithContext(ctx, func(tx *sql.Tx) (model.State, error) { return readContext(ctx, tx, tables) }, fn)
}

func (s *Store) updateWithContext(ctx context.Context, load func(*sql.Tx) (model.State, error), fn func(*model.State) error) error {
	tx, e := s.db.BeginTx(ctx, nil)
	if e != nil {
		return e
	}
	defer tx.Rollback()
	return finishUpdate(tx, applyUpdate(ctx, tx, load, fn))
}

var errUnchanged = errors.New("unchanged transaction")

func finishUpdate(tx *sql.Tx, err error) error {
	if err == errUnchanged {
		return nil
	}
	if err != nil {
		return err
	}
	return tx.Commit()
}

func applyUpdate[T sqlWriter](ctx context.Context, tx T, load func(T) (model.State, error), fn func(*model.State) error) error {
	// Acquire the write lock before reading. This fences separate processes too.
	if _, e := tx.ExecContext(ctx, "UPDATE metadata SET id=id WHERE id=1"); e != nil {
		return e
	}
	before, e := load(tx)
	if e != nil {
		return e
	}
	after := before.Clone()
	if e = fn(&after); e != nil {
		return e
	}
	if after.Schema != model.Schema {
		return ErrSchema
	}
	model.PruneDependencies(&before, &after)
	if e = model.AdvanceUserRevisions(&before, &after); e != nil {
		return e
	}
	if before.Equal(after) {
		return errUnchanged
	}
	if model.NetworkPolicyChanged(&before, &after) {
		after.Revision++
	}
	for _, save := range []func() error{
		func() error { return saveMap(ctx, tx, "users", before.Users, after.Users) },
		func() error { return saveMap(ctx, tx, "resources", before.Resources, after.Resources) },
		func() error { return saveMap(ctx, tx, "devices", before.Devices, after.Devices) },
		func() error { return saveMap(ctx, tx, "vpn_leases", before.Leases, after.Leases) },
		func() error { return saveMap(ctx, tx, "credentials", before.Credentials, after.Credentials) },
		func() error { return saveMap(ctx, tx, "operation_keys", before.Operations, after.Operations) },
		func() error { return saveMap(ctx, tx, "hosts", before.Hosts, after.Hosts) },
		func() error { return saveMap(ctx, tx, "remote_grants", before.RemoteGrants, after.RemoteGrants) },
		func() error { return saveRemoteSessions(ctx, tx, before.RemoteSessions, after.RemoteSessions) },
		func() error {
			return saveMap(ctx, tx, "remote_operations", before.RemoteOperations, after.RemoteOperations)
		},
		func() error { return appendAudit(ctx, tx, after.Audit) },
	} {
		if e = save(); e != nil {
			return e
		}
	}
	if before.Revision != after.Revision || before.ObservedRevision != after.ObservedRevision || before.LastError != after.LastError {
		_, e = tx.ExecContext(ctx, "UPDATE metadata SET revision=?,observed_revision=?,last_error=? WHERE id=1", after.Revision, after.ObservedRevision, after.LastError)
	}
	return e
}

// ConsumeNonce atomically consumes a digest across callers and restarts. Expiry
// includes the accepted request clock-skew window; full tables fail closed.
func (s *Store) ConsumeNonce(ctx context.Context, key string, now, expires time.Time) error {
	if len(key) != 64 || !expires.After(now) || expires.Sub(now) > 2*time.Minute {
		return model.ErrUnauthorized
	}
	return s.groupWrite(ctx, func(tx *writeBatch) error { return insertNonce(ctx, tx, key, now, expires) })
}

func insertNonce(ctx context.Context, tx *writeBatch, key string, now, expires time.Time) error {
	// Claim the sweep under the same write lock as the insert. Don't even
	// prepare a range delete for the common case where the sweep isn't due.
	sweep, e := tx.ExecContext(ctx, "UPDATE metadata SET nonce_sweep_ms=? WHERE id=1 AND nonce_sweep_ms<=?", now.Add(time.Second).UnixMilli(), now.UnixMilli())
	if e != nil {
		return e
	}
	if due, err := sweep.RowsAffected(); err != nil {
		return err
	} else if due != 0 {
		if _, e = tx.ExecContext(ctx, "DELETE FROM ticket_nonces WHERE expires_ms<=?", now.UnixMilli()); e != nil {
			return e
		}
	}
	// Triggers maintain nonce_count. Look up the rejection reason only if
	// the capacity check or the primary key prevented the insert.
	result, e := tx.ExecContext(ctx, `INSERT INTO ticket_nonces(id,expires_ms)
		SELECT ?,? FROM metadata WHERE id=1 AND nonce_count<65536 ON CONFLICT(id) DO NOTHING`, key, expires.UnixMilli())
	if e != nil {
		return e
	}
	if n, err := result.RowsAffected(); err != nil || n == 1 {
		return err
	}
	var count int
	if e = tx.QueryRowContext(ctx, "SELECT nonce_count FROM metadata WHERE id=1").Scan(&count); e != nil {
		return e
	}
	if count >= 65536 {
		return model.ErrControlCapacity
	}
	return model.ErrUnauthorized
}
