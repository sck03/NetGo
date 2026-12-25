package store

import (
	"strings"
	"testing"
)

func TestGrantPaginationSeeksHostIndex(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rows, err := s.db.Query("EXPLAIN QUERY PLAN "+grantRowsSQL+grantSeek, "host", "cursor", 51)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	found := false
	for rows.Next() {
		var id, parent, unused int
		var plan string
		if err := rows.Scan(&id, &parent, &unused, &plan); err != nil {
			t.Fatal(err)
		}
		found = found || strings.Contains(plan, "SEARCH g USING INDEX remote_grants_host (host_id=? AND id>?)")
		if strings.Contains(plan, "TEMP B-TREE") {
			t.Fatal("unexpected page sort", plan)
		}
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if !found {
		t.Fatal("grant pagination no longer seeks within one host")
	}
}

func TestHistoryPaginationSeeksTimeIndex(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rows, err := s.db.Query("EXPLAIN QUERY PLAN "+historySQL+historySeek+historyOrder,
		"2026-11-27T00:00:00Z", "2026-11-28T00:00:00Z", "cursor", 51)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	found := false
	for rows.Next() {
		var id, parent, unused int
		var plan string
		if err := rows.Scan(&id, &parent, &unused, &plan); err != nil {
			t.Fatal(err)
		}
		if strings.Contains(plan, "TEMP B-TREE") {
			t.Fatalf("history sorted off index: %s", plan)
		}
		found = found || strings.Contains(plan, "SEARCH r USING INDEX remote_history_time")
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if !found {
		t.Fatal("history pagination scans newer history before the cursor")
	}
}
