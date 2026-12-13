package store

import (
	"context"
	"fmt"
	"netgo/internal/model"
	"path/filepath"
	"sort"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

// An opt-in disk baseline, not an API capacity claim. Each worker represents
// one active caller: durable nonce, real metadata mutation, then indexed read.
func BenchmarkDiskMixed(b *testing.B) {
	for _, workers := range []int{10, 50, 100} {
		b.Run(fmt.Sprintf("clients=%d", workers), func(b *testing.B) {
			s, err := Open(filepath.Join(b.TempDir(), "mixed.db"))
			if err != nil {
				b.Fatal(err)
			}
			defer s.Close()
			now := time.Now()
			credential := model.Credential{TokenHash: "admin", UserID: "admin", DeviceID: "admin", ExpiresAt: now.Add(time.Hour)}
			if err = s.Update(func(st *model.State) error {
				st.Users["admin"] = model.User{ID: "admin", Alias: "admin", Role: "admin"}
				st.Devices["admin"] = model.Device{ID: "admin", UserID: "admin"}
				st.Credentials["admin"] = credential
				for i := 0; i < workers; i++ {
					id := fmt.Sprint(i)
					st.Users[id] = model.User{ID: id, Alias: "user" + id}
				}
				return nil
			}); err != nil {
				b.Fatal(err)
			}
			latencies := make([]int64, b.N)
			var next atomic.Int64
			var wg sync.WaitGroup
			failures := make(chan error, workers)
			before := s.db.Stats()
			b.ResetTimer()
			for worker := 0; worker < workers; worker++ {
				wg.Add(1)
				go func(id string) {
					defer wg.Done()
					for {
						i := next.Add(1) - 1
						if i >= int64(b.N) {
							return
						}
						start := time.Now()
						ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
						err := s.ConsumeNonce(ctx, model.Hash(fmt.Sprint(i)), start, start.Add(time.Minute))
						if err == nil {
							err = s.UserMetadataUpdate(ctx, id, credential, func(st *model.State) error {
								u := st.Users[id]
								u.Name = fmt.Sprint(i)
								st.Users[id] = u
								return nil
							})
						}
						if err == nil {
							_, _, _, err = s.Identity(ctx, "admin")
						}
						cancel()
						if err != nil {
							failures <- err
							return
						}
						latencies[i] = time.Since(start).Nanoseconds()
					}
				}(fmt.Sprint(worker))
			}
			wg.Wait()
			b.StopTimer()
			close(failures)
			for err := range failures {
				b.Fatal(err)
			}
			sort.Slice(latencies, func(i, j int) bool { return latencies[i] < latencies[j] })
			if len(latencies) != 0 {
				b.ReportMetric(float64(latencies[(len(latencies)-1)*95/100])/1e6, "p95-ms")
				b.ReportMetric(float64(latencies[(len(latencies)-1)*99/100])/1e6, "p99-ms")
			}
			after := s.db.Stats()
			// The application queue is included in p95/p99, not in database/sql stats.
			b.ReportMetric(float64(after.WaitDuration-before.WaitDuration)/1e6, "pool-wait-ms")
		})
	}
}
