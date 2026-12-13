package diagnostics

import (
	"encoding/json"
	"maps"
	"netgo/internal/model"
	"netgo/internal/site"
	"netgo/internal/store"
	"testing"
	"time"
)

func TestReportUsesAdminCounts(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if err = db.Update(func(st *model.State) error {
		st.Users["u"] = model.User{ID: "u", Alias: "u"}
		st.Devices["admin"] = model.Device{ID: "admin", UserID: "u", ClientType: "admin"}
		st.Devices["device"] = model.Device{ID: "device", UserID: "u"}
		st.Resources["all"] = model.Resource{ID: "all", Protocol: "internet"}
		st.Leases["old"] = model.Lease{ID: "old", DeviceID: "device", UserID: "u", ExpiresAt: time.Now().Add(-time.Hour)}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	wire, err := Report(site.Config{}, db)
	if err != nil {
		t.Fatal(err)
	}
	var result struct {
		Counts  map[string]int
		Runtime RuntimeReport
	}
	if err = json.Unmarshal(wire, &result); err != nil {
		t.Fatal(err)
	}
	want := map[string]int{"users": 1, "devices": 1, "leases": 0, "resources": 0, "account_cleanups": 0}
	if !maps.Equal(result.Counts, want) || !maps.Equal(result.Runtime.Counts, want) {
		t.Fatal(result.Counts, result.Runtime.Counts)
	}
}
