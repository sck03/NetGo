package operations

import (
	"context"
	"encoding/json"
	"netgo/internal/serviceplan"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"slices"
	"syscall"
	"testing"
)

func TestUpgradeServicePermissionsWithRestrictiveUmask(t *testing.T) {
	root := t.TempDir()
	old := filepath.Join(root, "releases", "old")
	if err := os.MkdirAll(old, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(old, filepath.Join(root, "current")); err != nil {
		t.Fatal(err)
	}
	const nextVersion = "1.2.4"
	source, digest := testRelease(t, nextVersion)
	config := filepath.Join(t.TempDir(), "site.json")
	data, _ := json.Marshal(configuration())
	if err := os.WriteFile(config, data, 0600); err != nil {
		t.Fatal(err)
	}
	previous := syscall.Umask(0077)
	defer syscall.Umask(previous)
	var restartedDDNS, stoppedDDNS bool
	tx := ReleaseTransaction{Root: root, ConfigPath: config,
		Run: func(_ context.Context, name string, args ...string) error {
			if name == "systemctl" && slices.Contains(args, serviceplan.DDNS) {
				if args[0] == "start" {
					restartedDDNS = true
				}
				if args[0] == "stop" {
					stoppedDDNS = true
				}
			}
			return nil
		},
		Snapshot: func(context.Context) (string, error) { return "/protected/encrypted-snapshot", nil },
		Health:   func(context.Context, site.Config) error { return nil }}
	if err := tx.Upgrade(context.Background(), source, digest); err != nil {
		t.Fatal(err)
	}
	if !restartedDDNS || !stoppedDDNS {
		t.Fatal("running DDNS did not follow release", stoppedDDNS, restartedDDNS)
	}
	target := filepath.Join(root, "releases", nextVersion)
	for _, name := range append([]string{""}, Products...) {
		info, err := os.Stat(filepath.Join(target, name))
		if err != nil {
			t.Fatal(err)
		}
		if info.Mode().Perm() != 0755 {
			t.Fatalf("service cannot read/execute %q: %o", name, info.Mode().Perm())
		}
	}
	info, err := os.Stat(filepath.Join(root, "previous-release.json"))
	if err != nil || info.Mode().Perm() != 0600 {
		t.Fatal("recovery metadata permissions changed", err)
	}
}
