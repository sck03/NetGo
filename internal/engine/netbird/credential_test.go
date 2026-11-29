package netbird

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"testing"
	"time"
)

func TestCredentialRotationCommitsBeforeRevokingAndRecoversCleanup(t *testing.T) {
	path := filepath.Join(t.TempDir(), "management.json")
	now := time.Now().UTC()
	old := Credential{Token: "old-secret", UserID: "owner", TokenID: "old", ExpiresAt: now.Add(time.Hour)}
	if err := WriteCredential(path, old); err != nil {
		t.Fatal(err)
	}
	deletes, creates := 0, 0
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == "POST" {
			creates++
			saved, err := ReadCredential(path)
			if err != nil || saved.PendingName == "" {
				t.Error("missing durable creation intent", err)
			}
			json.NewEncoder(w).Encode(map[string]any{"plain_token": "new-secret", "personal_access_token": map[string]any{"id": "new", "expiration_date": now.Add(90 * 24 * time.Hour)}})
		} else if r.Method == "DELETE" {
			deletes++
			saved, err := ReadCredential(path)
			if err != nil || saved.Token != "new-secret" || r.Header.Get("Authorization") != "Token new-secret" {
				t.Error("revoked before replacement committed", err)
			}
			if deletes == 1 {
				w.WriteHeader(503)
			} else {
				w.WriteHeader(204)
			}
		} else {
			w.WriteHeader(200)
		}
	}))
	defer upstream.Close()
	m, err := NewManagement(upstream.URL, path, upstream.Client())
	if err != nil {
		t.Fatal(err)
	}
	if err = m.MaintainCredential(context.Background(), now); err == nil {
		t.Fatal("cleanup failure hidden")
	}
	saved, err := ReadCredential(path)
	if err != nil || saved.TokenID != "new" || saved.PreviousID != "old" {
		t.Fatal(saved.TokenID, saved.PreviousID, err)
	}
	if err = m.MaintainCredential(context.Background(), now); err != nil {
		t.Fatal(err)
	}
	saved, _ = ReadCredential(path)
	if creates != 1 || deletes != 2 || saved.PreviousID != "" {
		t.Fatal(creates, deletes, saved.PreviousID)
	}
	if err = m.CheckUserDeletion(context.Background(), "owner"); err == nil {
		t.Fatal("management identity deletion allowed")
	}
	if err = m.CheckUserDeletion(context.Background(), "ordinary"); err != nil {
		t.Fatal(err)
	}
}

func TestCredentialFailedReplacementPreservesOldToken(t *testing.T) {
	path := filepath.Join(t.TempDir(), "management.json")
	now := time.Now().UTC()
	if err := WriteCredential(path, Credential{Token: "old", UserID: "owner", TokenID: "old", ExpiresAt: now.Add(time.Hour)}); err != nil {
		t.Fatal(err)
	}
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(503) }))
	defer upstream.Close()
	m, _ := NewManagement(upstream.URL, path, upstream.Client())
	if err := m.MaintainCredential(context.Background(), now); err == nil {
		t.Fatal("creation failure hidden")
	}
	saved, _ := ReadCredential(path)
	if saved.Token != "old" || saved.PendingName == "" {
		t.Fatal("old credential or retry intent lost")
	}
}
