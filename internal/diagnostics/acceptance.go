package diagnostics

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"time"

	"netgo/internal/model"
	"netgo/internal/site"
)

// A local operator installs the reviewed report beside the site database.
// The file is informational only. It never controls access or release gates.
type networkAcceptance struct {
	Schema    int               `json:"schema"`
	Suite     string            `json:"suite"`
	SiteID    string            `json:"site_id"`
	Revision  uint64            `json:"config_revision"`
	Version   string            `json:"version"`
	Generated time.Time         `json:"generated"`
	Cases     map[string]string `json:"cases"`
}

func readAcceptance(c site.Config) (a networkAcceptance) {
	if c.Database == "" || c.Database == ":memory:" {
		return
	}
	const limit = 4096
	path := filepath.Join(filepath.Dir(c.Database), "network-acceptance.json")
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() > limit {
		return
	}
	f, err := os.Open(path)
	if err != nil {
		return
	}
	defer f.Close()
	opened, err := f.Stat()
	if err != nil || !os.SameFile(info, opened) {
		return
	}
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || len(data) > limit {
		return
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	if dec.Decode(&a) != nil || dec.Decode(new(any)) != io.EOF {
		return networkAcceptance{}
	}
	return
}

func (a networkAcceptance) status(c site.Config, now time.Time) (string, string) {
	const unknown = "NOT-RUN"
	if a.Schema != 1 || a.Suite != "network" || a.SiteID == "" || a.SiteID != c.Site.ID ||
		a.Revision == 0 || a.Revision != c.Site.ConfigRevision || a.Version != model.Version ||
		a.Generated.IsZero() || a.Generated.After(now) {
		return unknown, ""
	}
	const total = 33
	reviewed, failed := 0, false
	for i := 1; i <= total; i++ {
		outcome, ok := a.Cases[fmt.Sprintf("A%02d", i)]
		if !ok {
			continue
		}
		if outcome != "FAIL" && outcome != "PASS" {
			return unknown, ""
		}
		failed = failed || outcome == "FAIL"
		reviewed++
	}
	if reviewed != len(a.Cases) || !failed && reviewed != total {
		return unknown, ""
	}
	stamp := a.Generated.UTC().Format(time.RFC3339)
	if failed {
		return "FAIL", stamp
	}
	return "PASS", stamp
}
