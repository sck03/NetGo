package api

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"fmt"
	"net/http"
	"net/http/httptest"
	"netgo/internal/client"
	"netgo/internal/model"
	"netgo/internal/store"
	"path/filepath"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

// BenchmarkHTTPSAdminPage measures a full page over loopback, including the
// native client's signature, durable nonce, SQL read and JSON round trip.
// This is a closed workload, not a bound on latency for a deployed site.
func BenchmarkHTTPSAdminPage(b *testing.B) {
	const callers = 50
	db, err := store.Open(filepath.Join(b.TempDir(), "api.db"))
	if err != nil {
		b.Fatal(err)
	}
	defer db.Close()
	s := Server{Store: db}
	server := httptest.NewTLSServer(s.Handler())
	defer server.Close()
	httpClient := server.Client()
	httpClient.Timeout = 10 * time.Second
	httpClient.Transport.(*http.Transport).MaxIdleConnsPerHost = callers
	var clients [callers]*client.Remote
	err = db.Update(func(st *model.State) error {
		for i := range clients {
			pub, key, err := ed25519.GenerateKey(rand.Reader)
			if err != nil {
				return err
			}
			id, token := fmt.Sprintf("admin%02d", i), model.ID()
			st.Users[id] = model.User{ID: id, Alias: id, Role: "admin"}
			st.Devices[id] = model.Device{ID: id, UserID: id, PublicKey: base64.RawURLEncoding.EncodeToString(pub)}
			hash := model.Hash(token)
			st.Credentials[hash] = model.Credential{TokenHash: hash, UserID: id, DeviceID: id, ExpiresAt: time.Now().Add(time.Hour)}
			clients[i] = &client.Remote{HTTP: httpClient, Origin: server.URL, Token: token, Private: key}
		}
		return nil
	})
	if err != nil {
		b.Fatal(err)
	}
	latencies := make([]time.Duration, b.N)
	var next atomic.Int64
	var workers sync.WaitGroup
	start := make(chan struct{})
	for _, remote := range clients {
		workers.Go(func() {
			<-start
			for {
				i := next.Add(1) - 1
				if i >= int64(b.N) {
					return
				}
				var page AdminPageState
				begin := time.Now()
				err := remote.Call(b.Context(), http.MethodGet, "/netgo/v2/admin/state?section=users", nil, &page, "")
				latencies[i] = time.Since(begin)
				if err != nil || len(page.Users) != callers || page.NextAfter != "" {
					b.Errorf("request %d: users=%d next=%q err=%v", i, len(page.Users), page.NextAfter, err)
					return
				}
			}
		})
	}
	b.ResetTimer()
	close(start)
	workers.Wait()
	b.StopTimer()
	if b.Failed() {
		return
	}
	slices.Sort(latencies)
	for _, p := range []int{50, 95, 99} {
		b.ReportMetric(float64(latencies[(b.N*p-1)/100])/float64(time.Millisecond), fmt.Sprintf("p%d-ms", p))
	}
}
