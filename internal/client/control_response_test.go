package client

import (
	"crypto/ed25519"
	"crypto/rand"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestLeaseRecovery(t *testing.T) {
	_, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for _, status := range []int{http.StatusOK, http.StatusConflict} {
		var key, payload, nonce string
		requests := 0
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			requests++
			raw, _ := io.ReadAll(r.Body)
			k, n := r.Header.Get("Idempotency-Key"), r.Header.Get("X-NetGo-Nonce")
			if k == "" || n == "" || r.URL.Path != "/netgo/v2/sessions" {
				t.Error("missing lease proof or unexpected path")
			}
			if requests == 1 {
				key, payload, nonce = k, string(raw), n
				w.WriteHeader(status)
				io.WriteString(w, `{"id":`)
				return
			}
			if key != k || payload != string(raw) || n == nonce {
				t.Error("operation or proof mismatch")
			}
			io.WriteString(w, `{"id":"original"}`)
		}))
		r := &Remote{HTTP: server.Client(), Origin: server.URL, Token: "token", Private: private}
		lease, err := r.acquireLease(t.Context(), "peer", 9, true)
		server.Close()
		if status == http.StatusOK {
			if err != nil || lease.ID != "original" || requests != 2 {
				t.Fatal(lease, requests, err)
			}
		} else if err == nil || requests != 1 {
			t.Fatal("business rejection replayed", requests, err)
		}
	}
}

func TestTruncatedControlResponseCanBeRecoveredWithFreshProof(t *testing.T) {
	_, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	var nonce string
	requests := 0
	s := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests++
		if r.Header.Get("Idempotency-Key") != "same-operation-key" {
			t.Error("changed logical operation")
		}
		next := r.Header.Get("X-NetGo-Nonce")
		if next == "" || next == nonce {
			t.Error("proof replayed")
		}
		nonce = next
		w.Header().Set("Content-Type", "application/json")
		if requests == 1 {
			io.WriteString(w, `{"session":`)
			return
		}
		io.WriteString(w, `{"session":"created"}`)
	}))
	defer s.Close()
	r := &Remote{HTTP: s.Client(), Origin: s.URL, Token: "token", Private: private}
	var result map[string]string
	err = r.Call(t.Context(), "POST", "/netgo/v2/remote/sessions", map[string]string{"host_id": "h"}, &result, "same-operation-key")
	if err == nil || err.Error() != "control_unreachable" {
		t.Fatalf("unknown result classified incorrectly: %v", err)
	}
	if err = r.Call(t.Context(), "POST", "/netgo/v2/remote/sessions", map[string]string{"host_id": "h"}, &result, "same-operation-key"); err != nil {
		t.Fatal(err)
	}
	if result["session"] != "created" || requests != 2 {
		t.Fatal(result, requests)
	}
}
