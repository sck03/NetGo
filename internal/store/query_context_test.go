package store

import (
	"context"
	"errors"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestQueryCancellationAfterTransactionStarted(t *testing.T) {
	s, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if err = s.Update(func(st *model.State) error { st.Users["u"] = model.User{ID: "u"}; return nil }); err != nil {
		t.Fatal(err)
	}
	// Keep the transaction alive independently. These assertions exercise SQL
	// cancellation, rather than just cancellation while waiting for a pool slot.
	tx, err := s.db.BeginTx(t.Context(), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if _, err = accountCreation(ctx, "u", "", "")(tx); !errors.Is(err, context.Canceled) {
		t.Fatal("account lookup discarded cancellation", err)
	}
	if err = saveMap(ctx, tx, "users", map[string]model.User{}, map[string]model.User{"other": {ID: "other"}}); !errors.Is(err, context.Canceled) {
		t.Fatal("row write discarded cancellation", err)
	}
	if err = appendAudit(ctx, tx, []model.Event{{}}); !errors.Is(err, context.Canceled) {
		t.Fatal("audit discarded cancellation", err)
	}
	query, stop := context.WithTimeout(t.Context(), 30*time.Millisecond)
	defer stop()
	start := time.Now()
	err = readRowsContext(query, tx, "users", map[string]model.User{}, `WHERE (WITH RECURSIVE counter(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM counter WHERE n<100000000) SELECT sum(n) FROM counter)>0`)
	if err == nil || query.Err() == nil || time.Since(start) > time.Second {
		t.Fatal("running query did not stop at its deadline", err, query.Err())
	}
	var count int
	if err = tx.QueryRowContext(t.Context(), "SELECT count(*) FROM users").Scan(&count); err != nil || count != 1 {
		t.Fatal("cancelled writes escaped or connection unusable", count, err)
	}
}
