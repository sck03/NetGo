package store

import (
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const cleanupNow = "2026-12-15T00:00:00Z"

func TestSessionCleanupLeaseOwnersAndExpiry(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	now, err := time.Parse(time.RFC3339, cleanupNow)
	if err != nil {
		t.Fatal(err)
	}
	step := func(sql string, want bool) {
		t.Helper()
		if _, err := s.db.Exec(sql); err != nil {
			t.Fatal(err)
		}
		due, err := s.SessionCleanupDue(t.Context(), now)
		if err != nil || due != want {
			t.Fatalf("due=%t want=%t err=%v", due, want, err)
		}
	}
	step(`INSERT INTO users(id,data) VALUES ('inactive','{"disabled":true}'), ('u','{"expires_at":"0001-01-01T00:00:00Z"}')`, false)
	step(`INSERT INTO devices(id,data) VALUES ('a','{"user_id":"u"}'), ('b','{"user_id":"u"}')`, false)
	step(`INSERT INTO vpn_leases(id,data) SELECT id,json_object('user_id',user_id,'device_id',id,'expires_at','2026-12-15T00:01:00Z') FROM devices`, false)
	step(`UPDATE users SET data='{"disabled":true}' WHERE id='u'`, true)
	step(`UPDATE users SET data='{"expires_at":"2026-12-15T08:00:00+08:00"}' WHERE id='u'`, true)
	step(`UPDATE users SET data='{"expires_at":"2026-12-15T00:00:01Z"}' WHERE id='u'`, false)
	step(`UPDATE vpn_leases SET data=json_set(data,'$.expires_at','2026-12-15T00:00:00Z') WHERE id='b'`, true)
	step(`DELETE FROM vpn_leases WHERE id='b'`, false)
}

func TestSessionCleanupPlan(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rows, err := s.reader.Query("EXPLAIN QUERY PLAN "+sessionCleanupSQL, cleanupNow)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var plan string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		if err := rows.Scan(&id, &parent, &unused, &detail); err != nil {
			t.Fatal(err)
		}
		plan += detail + "\n"
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	for _, index := range []string{"operation_expiry", "credentials_expiry", "vpn_lease_expiry", "admin_devices", "credentials_device", "SEARCH u USING INDEX"} {
		if !strings.Contains(plan, index) {
			t.Fatalf("missing %s in plan:\n%s", index, plan)
		}
	}
}

func BenchmarkSessionCleanupDue(b *testing.B) {
	for _, devices := range []int{1, 5} {
		s, err := Open(filepath.Join(b.TempDir(), "cleanup.db"))
		if err != nil {
			b.Fatal(err)
		}
		b.Cleanup(func() { s.Close() })
		for _, sql := range []string{
			`WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<=4999)
			INSERT INTO users(id,data) SELECT i,json_object('expires_at','0001-01-01T00:00:00Z','disabled',0,'payload',hex(zeroblob(200))) FROM n`,
			fmt.Sprintf(`WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<=4999)
			INSERT INTO devices(id,data) SELECT i,json_object('user_id',((i-1)/%d)+1) FROM n`, devices),
			`INSERT INTO vpn_leases(id,data) SELECT id,json_object('user_id',user_id,'device_id',id,'expires_at','2026-12-15T00:01:00Z','payload',hex(zeroblob(210))) FROM devices`,
		} {
			if _, err := s.db.Exec(sql); err != nil {
				b.Fatal(err)
			}
		}
		const joined = `SELECT
		 EXISTS(SELECT 1 FROM operation_keys WHERE julianday(json_extract(data,'$.expires_at')) <= julianday(?1)) OR
		 EXISTS(SELECT 1 FROM credentials WHERE julianday(json_extract(data,'$.expires_at')) <= julianday(?1)) OR
		 EXISTS(SELECT 1 FROM vpn_leases l JOIN users u ON u.id=l.user_id WHERE
		 julianday(json_extract(l.data,'$.expires_at')) <= julianday(?1) OR json_extract(u.data,'$.disabled')=1 OR
		 (json_extract(u.data,'$.expires_at') NOT LIKE '0001-%' AND julianday(json_extract(u.data,'$.expires_at')) <= julianday(?1))) OR
		 EXISTS(SELECT 1 FROM devices d WHERE json_extract(d.data,'$.client_type')='admin' AND NOT EXISTS(SELECT 1 FROM credentials c WHERE c.device_id=d.id))`
		for _, tc := range []struct{ name, sql string }{{"joined", joined}, {"split", sessionCleanupSQL}} {
			b.Run(fmt.Sprintf("%d/%s", devices, tc.name), func(b *testing.B) {
				var due bool
				for b.Loop() {
					if err := s.reader.QueryRow(tc.sql, cleanupNow).Scan(&due); err != nil || due {
						b.Fatalf("due=%t err=%v", due, err)
					}
				}
			})
		}
	}
}
