package node

import (
	"context"
	"errors"
	"netgo/internal/backup"
	"netgo/internal/deployment"
	"netgo/internal/serviceplan"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestRenderedConfigurationFailureRestoresHigherRevision(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		if slices.Contains(args, serviceplan.DDNS) {
			t.Fatal("configuration transaction touched independent DDNS", args)
		}
		if name == "systemctl" && len(args) > 0 && (args[0] == "is-active" || args[0] == "is-enabled") {
			return nil, errors.New("inactive")
		}
		return nil, nil
	}}
	c := configFixture(t)
	c.Site.ConfigRevision = 2
	if err := m.writeConfig(c); err != nil {
		t.Fatal(err)
	}
	if err := m.saveInstallation(Installation{Owner: Owner, Role: "server", Status: "installed", Units: []string{serviceplan.DDNS}, Files: map[string]string{}, Links: map[string]string{}}); err != nil {
		t.Fatal(err)
	}
	secrets, err := deployment.NewSecrets()
	if err != nil {
		t.Fatal(err)
	}
	if err = m.json(filepath.Join(m.etc(), "rendered/secrets.json"), secrets); err != nil {
		t.Fatal(err)
	}
	next := c
	next.LeaseSeconds = 90
	// No completed setup journal: activation fails after the new files are written.
	if err = m.ApplyServerConfig(next, nil); err == nil {
		t.Fatal("activation failure hidden")
	}
	recovered, err := m.config()
	if err != nil {
		t.Fatal(err)
	}
	if recovered.LeaseSeconds != c.LeaseSeconds || recovered.Site.ConfigRevision != 4 {
		t.Fatal(recovered.LeaseSeconds, recovered.Site.ConfigRevision)
	}
	if _, err = os.Stat(filepath.Join(m.etc(), "Caddyfile")); !os.IsNotExist(err) {
		t.Fatal("new deployment file survived rollback")
	}
}

func TestContainerRestorePreflightsEveryRootBeforeReplacingData(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t)}
	if err := os.MkdirAll(m.base(), 0700); err != nil {
		t.Fatal(err)
	}
	root := filepath.Join(m.Root, "data")
	var err error
	if err = os.MkdirAll(root, 0700); err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(filepath.Join(root, "value"), []byte("original"), 0600); err != nil {
		t.Fatal(err)
	}
	plain, err := backup.Archive([]string{root})
	if err != nil {
		t.Fatal(err)
	}
	other := filepath.Join(m.Root, "other")
	if err = os.MkdirAll(other, 0700); err != nil {
		t.Fatal(err)
	}
	if err = m.restoreContainerData(plain, []string{other}); err == nil {
		t.Fatal("foreign backup mapping accepted")
	}
	got, err := os.ReadFile(filepath.Join(root, "value"))
	if err != nil || string(got) != "original" {
		t.Fatal("preflight changed live data", err)
	}
	if err = os.WriteFile(filepath.Join(root, "value"), []byte("updated"), 0600); err != nil {
		t.Fatal(err)
	}
	if err = m.restoreContainerData(plain, []string{root}); err != nil {
		t.Fatal(err)
	}
	got, err = os.ReadFile(filepath.Join(root, "value"))
	if err != nil || string(got) != "original" {
		t.Fatal("snapshot not restored", err)
	}
}

func TestContainerRestoreEmptyRoot(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t)}
	if err := os.MkdirAll(m.base(), 0700); err != nil {
		t.Fatal(err)
	}
	root := filepath.Join(m.Root, "empty-data")
	if err := os.MkdirAll(root, 0700); err != nil {
		t.Fatal(err)
	}
	plain, err := backup.Archive([]string{root})
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(filepath.Join(root, "later"), []byte("new"), 0600); err != nil {
		t.Fatal(err)
	}
	if err = m.restoreContainerData(plain, []string{root}); err != nil {
		t.Fatal(err)
	}
	entries, err := os.ReadDir(root)
	if err != nil || len(entries) != 0 {
		t.Fatal("empty root not restored", entries, err)
	}
	stages, _ := filepath.Glob(filepath.Join(m.base(), "restore-*"))
	if len(stages) != 0 {
		t.Fatal("disposable restore staging retained", stages)
	}
}
