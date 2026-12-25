package diagnostics

import (
	"context"
	"encoding/json"
	"netgo/internal/model"
	"netgo/internal/securefile"
	"netgo/internal/site"
	"netgo/internal/store"
	"runtime"
	"time"
)

func Report(c site.Config, s *store.Store) ([]byte, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	st, counts, e := s.AdminSummary(ctx, time.Now())
	if e != nil {
		return nil, e
	}
	monitor := NewMonitor()
	monitor.Sample(ctx, c)
	report := monitor.Snapshot(c, st, counts)
	return json.MarshalIndent(map[string]any{
		"generated_at": time.Now().UTC(), "version": model.Version, "go": runtime.Version(), "os": runtime.GOOS, "arch": runtime.GOARCH,
		"site_id": c.Site.ID, "config_revision": c.Site.ConfigRevision, "counts": counts,
		"revision": st.Revision, "observed_revision": st.ObservedRevision, "reconciliation_failed": st.LastError != "",
		"runtime": report, "process_scope": "diagnostic collector; use admin diagnostics for server process metrics", "network_acceptance": report.Acceptance,
	}, "", "  ")
}
func Write(path string, b []byte) error { return securefile.Create(path, b, 0600) }
