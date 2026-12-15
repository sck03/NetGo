package api

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"fmt"
	"net/http"
	"net/http/httptest"
	"netgo/internal/client"
	"netgo/internal/diagnostics"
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
	benchmarkHTTPSAdmin(b, false)
}

// Equal numbers of requests to users, devices, live sessions and overview.
// Use a multiple of four iterations to compare runs with the same mix.
func BenchmarkHTTPSAdminMixed(b *testing.B) {
	benchmarkHTTPSAdmin(b, true)
}

func benchmarkHTTPSAdmin(b *testing.B, mixed bool) {
	const callers = 50
	db, err := store.Open(filepath.Join(b.TempDir(), "api.db"))
	if err != nil {
		b.Fatal(err)
	}
	defer db.Close()
	s := Server{Store: db, Monitor: diagnostics.NewMonitor()}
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
			if mixed {
				st.Leases[id] = model.Lease{ID: id, UserID: id, DeviceID: id, IP: fmt.Sprintf("192.0.2.%d", i+1), ExpiresAt: time.Now().Add(time.Hour)}
			}
			hash := model.Hash(token)
			st.Credentials[hash] = model.Credential{TokenHash: hash, UserID: id, DeviceID: id, ExpiresAt: time.Now().Add(time.Hour)}
			clients[i] = &client.Remote{HTTP: httpClient, Origin: server.URL, Token: token, Private: key}
		}
		return nil
	})
	if err != nil {
		b.Fatal(err)
	}
	paths := []string{"state?section=users"}
	if mixed {
		paths = append(paths, "devices", "sessions", "summary")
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
				path := paths[int(i)%len(paths)]
				var reply any
				switch path {
				case "state?section=users":
					reply = new(AdminPageState)
				case "devices":
					reply = new(store.AdminDevicePage)
				case "sessions":
					reply = new(store.AdminSessionPage)
				case "summary":
					reply = new(AdminSummary)
				}
				begin := time.Now()
				err := remote.Call(b.Context(), http.MethodGet, "/netgo/v2/admin/"+path, nil, reply, "")
				latencies[i] = time.Since(begin)
				valid := false
				switch page := reply.(type) {
				case *AdminPageState:
					valid = len(page.Users) == callers && page.NextAfter == ""
				case *store.AdminDevicePage:
					valid = len(page.Devices) == callers && page.NextAfter == ""
				case *store.AdminSessionPage:
					valid = len(page.Sessions) == callers && page.NextAfter == ""
				case *AdminSummary:
					valid = page.Counts["users"] == callers && page.Counts["devices"] == callers && page.Counts["leases"] == callers
				}
				if err != nil || !valid {
					b.Errorf("request %d: path=%s valid=%v err=%v", i, path, valid, err)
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
	if mixed {
		for j, path := range paths {
			var times []time.Duration
			for i := j; i < b.N; i += len(paths) {
				times = append(times, latencies[i])
			}
			if len(times) != 0 {
				slices.Sort(times)
				b.ReportMetric(float64(times[(len(times)*95-1)/100])/float64(time.Millisecond), path+"-p95-ms")
			}
		}
	}
	slices.Sort(latencies)
	for _, p := range []int{50, 95, 99} {
		b.ReportMetric(float64(latencies[(b.N*p-1)/100])/float64(time.Millisecond), fmt.Sprintf("p%d-ms", p))
	}
}
