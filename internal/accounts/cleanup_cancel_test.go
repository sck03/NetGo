package accounts

import (
	"context"
	"errors"
	"io"
	"net/http"
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
	"netgo/internal/store"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestCancelledCleanupStillPersistsBackoff(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if err = db.Update(func(st *model.State) error {
		st.Users["u"] = model.User{ID: "u", Disabled: true, DeletePending: true}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	service := Service{Store: db}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err = service.cleanup(ctx, "u"); err == nil {
		t.Fatal("cleanup unexpectedly succeeded")
	}
	u, err := db.User(t.Context(), "u")
	if err != nil || !u.DeletePending || u.CleanupAttempts != 1 || !u.CleanupAfter.After(time.Now()) {
		t.Fatalf("cancelled cleanup lost its backoff: %+v, %v", u, err)
	}
}

type cleanupTransport struct {
	requests []string
	timeout  int
}

func (tr *cleanupTransport) RoundTrip(r *http.Request) (*http.Response, error) {
	tr.requests = append(tr.requests, r.Method+" "+r.URL.Path)
	if len(tr.requests) == tr.timeout {
		return nil, context.DeadlineExceeded
	}
	if r.Method == http.MethodGet {
		body := strings.NewReader(`[{"id":"upstream","email":"new@test"}]`)
		return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(body)}, nil
	}
	code := http.StatusNoContent
	if tr.timeout == 2 { // The first delete succeeded but its reply was lost.
		code = http.StatusNotFound
	}
	return &http.Response{StatusCode: code, Body: http.NoBody}, nil
}

func TestCreationCleanupTimeoutSurvivesRestart(t *testing.T) {
	for _, tc := range []struct {
		method, id, status, sequence string
		timeout                      int
	}{
		{"GET", "intent", "upstream_unavailable", "GET /api/users, GET /api/users, DELETE /api/users/upstream", 1},
		{"DELETE", "upstream", "cleanup_failed", "GET /api/users, DELETE /api/users/upstream, DELETE /api/users/upstream", 2},
	} {
		t.Run(tc.method, func(t *testing.T) {
			ctx := t.Context()
			path := filepath.Join(t.TempDir(), "accounts.db")
			open := func() *store.Store {
				db, err := store.Open(path)
				if err != nil {
					t.Fatal(err)
				}
				return db
			}
			transport := &cleanupTransport{timeout: tc.timeout}
			management := &netbird.Management{URL: "https://management.test", Client: &http.Client{Transport: transport}}
			db := open()
			intent := store.AccountCleanup{ID: "intent", Email: "new@test", Pending: true}
			if err := db.ReserveAccountCreation(ctx, intent); err != nil {
				db.Close()
				t.Fatal(err)
			}
			before := time.Now()
			service := Service{Store: db, Management: management}
			err := service.retryCreated(ctx)
			if closeErr := db.Close(); closeErr != nil {
				t.Fatal(closeErr)
			}
			if !errors.Is(err, context.DeadlineExceeded) || len(transport.requests) != tc.timeout {
				t.Fatal("expected upstream timeout", err)
			}

			db = open()
			defer db.Close()
			item, err := db.AccountCleanup(ctx, tc.id)
			if err != nil || item.Pending != (tc.method == "GET") || item.Status != tc.status || item.CleanupAttempts != 1 ||
				item.LastChecked.Before(before) || item.CleanupAfter.Before(item.LastChecked.Add(time.Minute)) {
				t.Fatalf("lost recovery state: %+v, %v", item, err)
			}
			// Check both sides of the persisted deadline without sleeping.
			if early, err := db.PendingAccountCleanups(ctx, item.CleanupAfter.Add(-time.Second), 10); err != nil || len(early) != 0 {
				t.Fatal("retried before backoff expired", early, err)
			}
			due, err := db.PendingAccountCleanups(ctx, item.CleanupAfter, 10)
			if err != nil || len(due) != 1 || due[0].ID != tc.id {
				t.Fatal("missing due task", due, err)
			}
			restarted := Service{Store: db, Management: management}
			if err := restarted.recoverCreation(ctx, due[0]); err != nil {
				t.Fatal(err)
			}
			if got := strings.Join(transport.requests, ", "); got != tc.sequence {
				t.Fatalf("recovery requests = %s, want %s", got, tc.sequence)
			}
			for _, id := range []string{"intent", "upstream"} {
				if _, err := db.AccountCleanup(ctx, id); !errors.Is(err, model.ErrNotFound) {
					t.Fatal("cleanup remains", id, err)
				}
			}
			if _, err := db.User(ctx, "upstream"); !errors.Is(err, model.ErrNotFound) {
				t.Fatal("unexpected local account", err)
			}
		})
	}
}
