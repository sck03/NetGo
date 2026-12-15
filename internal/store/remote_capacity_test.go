package store

import (
	"path/filepath"
	"strings"
	"testing"
)

const capacityCutoff = "2026-12-14T00:00:00Z"

func capacityStore(t testing.TB) *Store {
	t.Helper()
	s, err := Open(filepath.Join(t.TempDir(), "capacity.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { s.Close() })
	return s
}

func TestRemoteCapacityIndexesAndCutoff(t *testing.T) {
	s := capacityStore(t)
	tx, err := s.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback() // Live references are deferred until commit.
	_, err = tx.Exec(`WITH examples(state,closed) AS (VALUES ('issued',NULL),('active',NULL),
 ('closed','2026-12-13T23:59:59Z'),('closed',?),('closed','2026-12-14T09:00:00+08:00'))
 INSERT INTO remote_sessions(id,data) SELECT state||coalesce(closed,''),json_object('state',state,'closed_at',closed,'host_id',state,'user_id','u','controller_id','c') FROM examples`, capacityCutoff)
	if err != nil {
		t.Fatal(err)
	}
	var count int
	if err = tx.QueryRow(retainedSessionsSQL, capacityCutoff).Scan(&count); err != nil || count != 4 {
		t.Fatalf("count=%d err=%v", count, err)
	}
	rows, err := tx.Query("EXPLAIN QUERY PLAN "+retainedSessionsSQL, capacityCutoff)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var plan string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		if err = rows.Scan(&id, &parent, &unused, &detail); err != nil {
			t.Fatal(err)
		}
		plan += detail + "\n"
	}
	if err = rows.Err(); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(plan, "remote_history_expiry") || !(strings.Contains(plan, "remote_user_active") || strings.Contains(plan, "remote_host_active")) {
		t.Fatal(plan)
	}
}

func BenchmarkRemoteCapacity(b *testing.B) {
	s := capacityStore(b)
	_, err := s.db.Exec(`WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<60000)
 INSERT INTO remote_sessions(id,data) SELECT i,json_object('state','closed','closed_at',CASE WHEN i%4=0 THEN '2026-12-12T00:00:00Z' ELSE ? END,'user_id','u','host_id','h','controller_id','c','payload',hex(zeroblob(210))) FROM n`, capacityCutoff)
	if err != nil {
		b.Fatal(err)
	}
	for _, tc := range []struct{ name, query string }{
		{"scan", `SELECT count(*) FROM remote_sessions WHERE state!='closed' OR julianday(json_extract(data,'$.closed_at'))>=julianday(?)`},
		{"indexed", retainedSessionsSQL},
	} {
		b.Run(tc.name, func(b *testing.B) {
			var count int
			for b.Loop() {
				if err := s.db.QueryRow(tc.query, capacityCutoff).Scan(&count); err != nil || count != 45000 {
					b.Fatalf("count=%d err=%v", count, err)
				}
			}
		})
	}
}
