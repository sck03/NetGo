package store

import (
	"context"
	"database/sql"
	"errors"
	"netgo/internal/model"
	"sort"
	"time"
)

const adminPageSize = 50

const activeLeaseFilter = `julianday(json_extract(l.data,'$.expires_at'))>julianday(?)
 AND coalesce(json_extract(u.data,'$.disabled'),0)=0
 AND coalesce(json_extract(u.data,'$.delete_pending'),0)=0
 AND (json_extract(u.data,'$.expires_at') LIKE '0001-%' OR julianday(json_extract(u.data,'$.expires_at'))>julianday(?))`

// Summary counts rows inside the same snapshot as policy status without loading
// user, device or lease bodies into the overview poll.
func (s *Store) AdminSummary(ctx context.Context, now time.Time) (model.State, map[string]int, error) {
	counts := map[string]int{}
	st, err := s.viewWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		st, err := readContext(ctx, tx, 0)
		if err != nil {
			return st, err
		}
		var users, resources, devices, leases, cleanups int
		err = tx.QueryRowContext(ctx, `SELECT (SELECT count(*) FROM users),
   (SELECT count(*) FROM resources WHERE json_extract(data,'$.protocol')<>'internet'),
   (SELECT count(*) FROM devices WHERE coalesce(json_extract(data,'$.client_type'),'')<>'admin'),
		   (SELECT count(*) FROM vpn_leases l JOIN users u ON l.user_id=u.id WHERE `+activeLeaseFilter+`),
		   (SELECT count(*) FROM account_cleanups)`, now.UTC().Format(time.RFC3339Nano), now.UTC().Format(time.RFC3339Nano)).Scan(&users, &resources, &devices, &leases, &cleanups)
		counts = map[string]int{"users": users, "resources": resources, "devices": devices, "leases": leases, "account_cleanups": cleanups}
		return st, err
	})
	return st, counts, err
}

// Page lists share the state envelope but load only the page and the supporting
// options/labels needed to edit it. This is not a full policy snapshot.
func (s *Store) AdminPage(ctx context.Context, section, after string) (model.State, string, error) {
	if section != "users" && section != "resources" {
		return model.State{}, "", errors.New("invalid_admin_section")
	}
	next := ""
	st, err := s.viewWithContext(ctx, func(tx *sql.Tx) (model.State, error) {
		st := model.State{Users: make(map[string]model.User), Resources: make(map[string]model.Resource)}
		const page = "WHERE id>? ORDER BY id LIMIT ?"
		if section == "resources" {
			err := readRowsContext(ctx, tx, "resources", st.Resources, page, after, adminPageSize+1)
			next = trimPage(st.Resources, adminPageSize)
			return st, err
		}
		if err := readRowsContext(ctx, tx, "users", st.Users, page, after, adminPageSize+1); err != nil {
			return st, err
		}
		next = trimPage(st.Users, adminPageSize)
		ids := map[string]bool{}
		for _, user := range st.Users {
			for _, id := range user.Resources {
				ids[id] = true
			}
		}
		if len(ids) == 0 {
			return st, nil
		}
		return st, readRowsContext(ctx, tx, "resources", st.Resources, "WHERE id IN (SELECT value FROM json_each(?))", keyJSON(ids))
	})
	return st, next, err
}

func trimPage[T any](items map[string]T, limit int) string {
	if len(items) <= limit {
		return ""
	}
	ids := make([]string, 0, len(items))
	for id := range items {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	for _, id := range ids[limit:] {
		delete(items, id)
	}
	return ids[limit-1]
}
