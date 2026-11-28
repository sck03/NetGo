package controlpath

import (
	"crypto/x509"
	"io"
	"net/http"
	"net/http/httptest"
	"netgo/internal/site"
	"strings"
	"sync/atomic"
	"testing"
)

func TestSignedRequestsAreNotReplayedAfterServerConsumesProof(t *testing.T) {
	for _, body := range []string{"nil", "NoBody", "json"} {
		t.Run(body, func(t *testing.T) {
			var calls atomic.Int32
			server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path == "/warm" {
					w.WriteHeader(http.StatusNoContent)
					return
				}
				io.Copy(io.Discard, r.Body)
				if calls.Add(1) == 1 {
					conn, _, err := w.(http.Hijacker).Hijack()
					if err != nil {
						t.Error(err)
						return
					}
					conn.Close()
					return
				}
				w.WriteHeader(http.StatusUnauthorized)
			}))
			defer server.Close()
			roots := x509.NewCertPool()
			roots.AddCert(server.Certificate())
			selector := &Selector{Profile: site.Profile{Origin: server.URL}, Roots: roots,
				selected: site.Candidate{ID: "direct", Address: strings.TrimPrefix(server.URL, "https://")}}
			defer selector.CloseIdleConnections()
			client := selector.Client()
			warm, err := client.Get(server.URL + "/warm")
			if err != nil {
				t.Fatal(err)
			}
			warm.Body.Close()
			var input io.Reader
			method := http.MethodGet
			if body == "NoBody" {
				input = http.NoBody
			}
			if body == "json" {
				input = strings.NewReader("{}")
				method = http.MethodPost
			}
			req, _ := http.NewRequest(method, server.URL+"/signed", input)
			req.Header.Set("X-NetGo-Nonce", "consumed-nonce")
			req.Header.Set("Idempotency-Key", "same-operation")
			resp, err := client.Do(req)
			if resp != nil {
				resp.Body.Close()
			}
			if err == nil || calls.Load() != 1 {
				t.Fatalf("consumed proof replayed: calls=%d err=%v", calls.Load(), err)
			}
		})
	}
}
