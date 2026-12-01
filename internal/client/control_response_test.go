package client

import (
	"crypto/ed25519"
	"crypto/rand"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
)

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
