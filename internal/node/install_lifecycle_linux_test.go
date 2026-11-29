package node

import (
	"context"
	"encoding/json"
	"fmt"
	"netgo/internal/model"
	"netgo/internal/operations"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func serverPackage(t *testing.T, version string) (string, string) {
	t.Helper()
	root := physicalTemp(t)
	release := filepath.Join(root, "dist/linux-"+runtime.GOARCH)
	upstream := filepath.Join(root, "dist/upstream-linux-"+runtime.GOARCH)
	for _, dir := range []string{release, upstream} {
		if err := os.MkdirAll(dir, 0755); err != nil {
			t.Fatal(err)
		}
	}
	elf := make([]byte, 64)
	copy(elf, []byte("\x7fELF\x02\x01\x01"))
	elf[16] = 2
	elf[18] = 62
	if runtime.GOARCH == "arm64" {
		elf[18] = 183
	}
	for _, name := range ServerProducts {
		if err := os.WriteFile(filepath.Join(release, name), elf, 0755); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range ServerUpstream {
		if err := os.WriteFile(filepath.Join(upstream, name), elf, 0755); err != nil {
			t.Fatal(err)
		}
	}
	manifest, _ := json.Marshal(operations.ReleaseManifest{Version: version, Protocol: model.Protocol, Schema: model.Schema, OS: "linux", Arch: runtime.GOARCH})
	if err := os.WriteFile(filepath.Join(release, "release.json"), manifest, 0644); err != nil {
		t.Fatal(err)
	}
	var sums strings.Builder
	for _, name := range append(append([]string{}, ServerProducts...), "release.json") {
		hash, err := sha(filepath.Join(release, name))
		if err != nil {
			t.Fatal(err)
		}
		fmt.Fprintf(&sums, "%s  %s\n", hash, name)
	}
	if err := os.WriteFile(filepath.Join(release, "SHA256SUMS"), []byte(sums.String()), 0644); err != nil {
		t.Fatal(err)
	}
	return root, digest([]byte(sums.String()))
}

func TestFreshInstallSupportsUpgradeAndRetainsOwnership(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(context.Context, string, []string, []byte, []string) ([]byte, error) { return nil, nil }}
	source, _ := serverPackage(t, "0.3.0-dev")
	if err := m.Install(source); err != nil {
		t.Fatal(err)
	}
	state, err := m.installation()
	if err != nil {
		t.Fatal(err)
	}
	if err = m.verifyInstalled(state); err != nil {
		t.Fatal(err)
	}
	config := configFixture(t)
	if err = m.writeConfig(config); err != nil {
		t.Fatal(err)
	}
	next, hash := serverPackage(t, "0.3.1")
	tx := operations.ReleaseTransaction{Root: m.base(), ConfigPath: filepath.Join(m.etc(), "site.json"), Run: func(context.Context, string, ...string) error { return nil }, Snapshot: func(context.Context) (string, error) { return "encrypted", nil }, Health: func(context.Context, site.Config) error { return nil }, Activated: func(target string) error {
		state.Links[filepath.Join(m.base(), "current")] = target
		for _, name := range append(append([]string{}, ServerProducts...), "release.json", "SHA256SUMS") {
			path := filepath.Join(target, name)
			state.Files[path], err = sha(path)
			if err != nil {
				return err
			}
		}
		return m.saveInstallation(state)
	}}
	if err = tx.Upgrade(context.Background(), filepath.Join(next, "dist/linux-"+runtime.GOARCH), hash); err != nil {
		t.Fatal(err)
	}
	if err = m.verifyInstalled(state); err != nil {
		t.Fatal("upgrade broke installer ownership", err)
	}
	if err = tx.Rollback(context.Background()); err != nil {
		t.Fatal(err)
	}
	if err = m.verifyInstalled(state); err != nil {
		t.Fatal("rollback broke installer ownership", err)
	}
}
