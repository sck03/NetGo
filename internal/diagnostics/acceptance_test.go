package diagnostics

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"netgo/internal/model"
	"netgo/internal/site"
)

func TestNetworkAcceptanceScope(t *testing.T) {
	dir := t.TempDir()
	c := site.Config{Database: filepath.Join(dir, "site.db"), Site: site.Profile{ID: "lab", ConfigRevision: 2}}
	now := time.Now()
	a := networkAcceptance{Schema: 1, Suite: "network", SiteID: "lab", Revision: 2, Version: model.Version, Generated: now, Cases: map[string]string{}}
	check := func(want string) {
		t.Helper()
		data, err := json.Marshal(a)
		if err != nil {
			t.Fatal(err)
		}
		if err = os.WriteFile(filepath.Join(dir, "network-acceptance.json"), data, 0600); err != nil {
			t.Fatal(err)
		}
		status, stamp := readAcceptance(c).status(c, now)
		if status != want || (stamp == "") != (status == "NOT-RUN") {
			t.Fatal(status, stamp, want)
		}
	}
	a.Cases["A01"] = "FAIL"
	check("FAIL")
	a.Cases["A01"] = "PASS"
	check("NOT-RUN")
	for i := 2; i <= 33; i++ {
		a.Cases[fmt.Sprintf("A%02d", i)] = "PASS"
	}
	check("PASS")
	c.Site.ConfigRevision++
	check("NOT-RUN")
	c.Site.ConfigRevision--
	a.Generated = now.Add(time.Hour)
	check("NOT-RUN")
	a.Generated = now
	a.Cases["A34"] = "PASS"
	check("NOT-RUN")
}
