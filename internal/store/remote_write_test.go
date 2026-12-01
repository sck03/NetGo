package store

import (
	"encoding/json"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestRemoteReplacementClosesOnceBeforeClaimingHost(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	tx, err := s.db.BeginTx(t.Context(), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	// Deferred foreign keys are checked at commit; this test rolls back after
	// exercising the immediate host index and observing actual UPDATE statements.
	old := model.RemoteSession{ID: "old", UserID: "u", HostID: "h", ControllerID: "c", State: "active"}
	raw, _ := json.Marshal(old)
	for _, q := range []string{
		`CREATE TEMP TABLE writes(count INTEGER NOT NULL)`,
		`INSERT INTO writes VALUES(0)`,
		`CREATE TEMP TRIGGER count_remote_updates AFTER UPDATE ON remote_sessions BEGIN UPDATE writes SET count=count+1; END`,
	} {
		if _, err = tx.ExecContext(t.Context(), q); err != nil {
			t.Fatal(err)
		}
	}
	if _, err = tx.ExecContext(t.Context(), "INSERT INTO remote_sessions(id,data) VALUES(?,?)", old.ID, string(raw)); err != nil {
		t.Fatal(err)
	}
	closed := old
	closed.State, closed.ClosedAt = "closed", time.Now().UTC()
	next := old
	next.ID = "new"
	before := map[string]model.RemoteSession{old.ID: old}
	after := map[string]model.RemoteSession{old.ID: closed, next.ID: next}
	if err = saveRemoteSessions(t.Context(), tx, before, after); err != nil {
		t.Fatal(err)
	}
	var writes, active int
	if err = tx.QueryRow("SELECT count FROM writes").Scan(&writes); err != nil {
		t.Fatal(err)
	}
	if err = tx.QueryRow("SELECT count(*) FROM remote_sessions WHERE state='active'").Scan(&active); err != nil {
		t.Fatal(err)
	}
	if writes != 1 || active != 1 {
		t.Fatalf("writes=%d active=%d", writes, active)
	}
}
