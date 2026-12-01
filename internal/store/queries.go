package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"netgo/internal/model"
	"time"
)

// Identity reads only the indexed credential and its two owners in one snapshot.
func (s *Store) Identity(ctx context.Context, hash string) (model.Credential, model.User, model.Device, error) {
	return s.identity(ctx, hash, false)
}

// RefreshIdentity is restricted to signed refresh retries, never business APIs.
func (s *Store) RefreshIdentity(ctx context.Context, previous string) (model.Credential, model.User, model.Device, error) {
	return s.identity(ctx, previous, true)
}

func (s *Store) identity(ctx context.Context, hash string, recovery bool) (model.Credential, model.User, model.Device, error) {
	var c model.Credential
	var u model.User
	var d model.Device
	var cr, ur, dr []byte
	where := "c.id=?"
	if recovery {
		where = "json_extract(c.data,'$.refresh.previous_hash')=?"
	}
	var current string
	err := s.reader.QueryRowContext(ctx, `SELECT c.id,c.data,u.data,d.data FROM credentials c JOIN users u ON u.id=c.user_id JOIN devices d ON d.id=c.device_id WHERE `+where, hash).Scan(&current, &cr, &ur, &dr)
	if errors.Is(err, sql.ErrNoRows) {
		err = model.ErrUnauthorized
	}
	if err != nil {
		return c, u, d, err
	}
	for _, v := range []struct {
		raw []byte
		dst any
	}{{cr, &c}, {ur, &u}, {dr, &d}} {
		if err = json.Unmarshal(v.raw, v.dst); err != nil {
			return c, u, d, err
		}
	}
	c.TokenHash = current
	if recovery && (c.Recovery == nil || !time.Now().Before(c.Recovery.Until)) {
		return c, u, d, model.ErrUnauthorized
	}
	return c, u, d, nil
}

type AuditEntry struct {
	Sequence int64 `json:"sequence"`
	model.Event
}
type AuditPage struct {
	Events     []AuditEntry `json:"events"`
	NextBefore int64        `json:"next_before"`
}

// Audit uses a stable sequence cursor. Concurrent appends never shift older pages.
func (s *Store) Audit(ctx context.Context, before int64, limit int) (AuditPage, error) {
	page := AuditPage{Events: []AuditEntry{}}
	if limit < 1 || limit > 100 || before < 0 {
		return page, errors.New("invalid audit cursor or limit")
	}
	rows, err := s.reader.QueryContext(ctx, "SELECT sequence,data FROM audit_events WHERE (?=0 OR sequence<?) ORDER BY sequence DESC LIMIT ?", before, before, limit+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		var item AuditEntry
		var raw []byte
		if err = rows.Scan(&item.Sequence, &raw); err != nil {
			return page, err
		}
		if len(page.Events) == limit {
			page.NextBefore = page.Events[len(page.Events)-1].Sequence
			break
		}
		if err = json.Unmarshal(raw, &item.Event); err != nil {
			return page, err
		}
		page.Events = append(page.Events, item)
	}
	return page, rows.Err()
}

// Updates receive only newly appended events; audit history is never loaded into
// policy transactions. Retention is enforced by SQLite after appending.
func appendAudit(ctx context.Context, tx *sql.Tx, events []model.Event) error {
	if len(events) == 0 {
		return nil
	}
	for _, event := range events {
		raw, e := json.Marshal(event)
		if e != nil {
			return e
		}
		if _, e = tx.ExecContext(ctx, "INSERT INTO audit_events(data) VALUES(?)", string(raw)); e != nil {
			return e
		}
	}
	_, e := tx.ExecContext(ctx, "DELETE FROM audit_events WHERE sequence <= (SELECT coalesce(max(sequence),0)-10000 FROM audit_events)")
	return e
}

func saveRemoteSessions(ctx context.Context, tx *sql.Tx, before, after map[string]model.RemoteSession) error {
	// SQLite partial unique indexes are immediate: release occupied hosts first.
	for id, old := range before {
		if next, ok := after[id]; ok && old.State != "closed" && next.State == "closed" {
			raw, e := json.Marshal(next)
			if e != nil {
				return e
			}
			if _, e = tx.ExecContext(ctx, "UPDATE remote_sessions SET data=? WHERE id=?", string(raw), id); e != nil {
				return e
			}
			// The complete row is persisted; avoid a second write in saveMap.
			before[id] = next
		}
	}
	return saveMap(ctx, tx, "remote_sessions", before, after)
}

// Scopes keep high-frequency queries independent from unrelated domain tables.
// Write scopes are package-private; domain entry points name the loaded contract.
type scope uint16

const (
	users scope = 1 << iota
	resources
	devices
	leases
	credentials
	operations
	hosts
	grants
	remoteSessions
	remoteOperations
)
const allTables = users | resources | devices | leases | credentials | operations | hosts | grants | remoteSessions | remoteOperations

func (s *Store) PolicyView(ctx context.Context) (model.State, error) {
	return s.viewWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		st, err := readContext(ctx, tx, users|resources|devices|leases|credentials|hosts|grants)
		if err == nil {
			err = readRowsContext(ctx, tx, "remote_sessions", st.RemoteSessions, "WHERE state IN ('issued','active')")
		}
		return st, err
	})
}
func (s *Store) UserByAlias(ctx context.Context, alias string) (model.User, error) {
	var u model.User
	var raw []byte
	e := s.reader.QueryRowContext(ctx, "SELECT data FROM users WHERE alias=lower(?)", alias).Scan(&raw)
	if errors.Is(e, sql.ErrNoRows) {
		return u, model.ErrUnauthorized
	}
	if e != nil {
		return u, e
	}
	e = json.Unmarshal(raw, &u)
	return u, e
}

// PolicyStatus reads only the metadata row; connection bursts need not materialize
// every account, lease and resource just to discover an unchanged revision.
func (s *Store) PolicyStatus(ctx context.Context) (revision, observed uint64, message string, err error) {
	err = s.reader.QueryRowContext(ctx, "SELECT revision,observed_revision,last_error FROM metadata WHERE id=1").Scan(&revision, &observed, &message)
	return
}
