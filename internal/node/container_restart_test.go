package node

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func TestContainerRestartRetriesOwnedSteps(t *testing.T) {
	failed := true
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		if name != "systemctl" {
			t.Fatalf("unexpected command: %s", name)
		}
		if args[0] == "enable" && failed {
			return nil, errors.New("interrupted enable")
		}
		return nil, nil
	}}
	state := Installation{Owner: Owner, Role: "server", Runtime: "compose", Status: "uninstalled", Files: map[string]string{}, Links: map[string]string{}}
	if err := m.saveInstallation(state); err != nil {
		t.Fatal(err)
	}
	if _, err := m.restoreContainer(state); err == nil {
		t.Fatal("injected failure ignored")
	}
	persisted, err := m.installation()
	if err != nil || persisted.Status != "uninstalled" {
		t.Fatal("restore committed before enable", err)
	}
	failed = false
	if _, err = m.restoreContainer(persisted); err != nil {
		t.Fatal("owned unit blocked retry", err)
	}
	persisted, err = m.installation()
	if err != nil || persisted.Status != "installed" {
		t.Fatal("restore did not commit", err)
	}
	if err = m.verifyInstalled(persisted); err != nil {
		t.Fatal(err)
	}
}

func TestContainerRestartPreflightPreservesForeignUnit(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t)}
	unit := m.path("/etc/systemd/system/netgo-container.service")
	if err := m.write(unit, []byte("foreign"), 0644); err != nil {
		t.Fatal(err)
	}
	link := m.path("/usr/local/bin/ng")
	state := Installation{Owner: Owner, Role: "server", Runtime: "compose", Status: "uninstalled", Links: map[string]string{link: filepath.Join(m.base(), "container/netgoctl")}}
	if _, err := m.restoreContainer(state); err == nil {
		t.Fatal("foreign unit accepted")
	}
	if _, err := os.Lstat(link); !os.IsNotExist(err) {
		t.Fatal("preflight created a shortcut", err)
	}
	data, err := os.ReadFile(unit)
	if err != nil || string(data) != "foreign" {
		t.Fatal("foreign unit overwritten", err)
	}
}

func TestContainerRestartReusesOwnedShortcut(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(context.Context, string, []string, []byte, []string) ([]byte, error) { return nil, nil }}
	binary := filepath.Join(m.base(), "container", "netgoctl")
	link := m.path("/usr/local/bin/ng")
	if err := m.write(binary, []byte("owned"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Dir(link), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(binary, link); err != nil {
		if runtime.GOOS == "windows" {
			t.Skipf("symlink privilege unavailable: %v", err)
		}
		t.Fatal(err)
	}
	state := Installation{Owner: Owner, Role: "server", Runtime: "compose", Status: "uninstalled", Files: map[string]string{binary: digest([]byte("owned"))}, Links: map[string]string{link: binary}}
	if _, err := m.restoreContainer(state); err != nil {
		t.Fatal("owned shortcut blocked retry", err)
	}
	if target, err := os.Readlink(link); err != nil || target != binary {
		t.Fatal("shortcut changed", err)
	}
}
