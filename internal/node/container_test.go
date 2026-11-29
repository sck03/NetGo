package node

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestContainerRuntimeDoesNotExecuteSystemdOrRouterOnHost(t *testing.T) {
	var commands []string
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		if name != "docker" {
			return nil, errors.New("unexpected host executable: " + name)
		}
		commands = append(commands, strings.Join(args, " "))
		return []byte("running-id"), nil
	}}
	if err := m.saveInstallation(Installation{Owner: Owner, Role: "server", Runtime: "compose"}); err != nil {
		t.Fatal(err)
	}
	if err := m.service("start", "netgo-server"); err != nil {
		t.Fatal(err)
	}
	if !m.active("netgo-server") {
		t.Fatal("running container not recognized")
	}
	if _, err := m.command(filepath.Join(m.base(), "upstream/netbird"), "status"); err != nil {
		t.Fatal(err)
	}
	if len(commands) != 3 || !strings.Contains(commands[0], "up -d --no-deps netgo-server") || !strings.Contains(commands[2], "exec -T netgo-router") {
		t.Fatal(commands)
	}
}

func TestContainerImageReferenceRejectsImplicitAndInjectedTags(t *testing.T) {
	for _, value := range []string{"ghcr.io/org/server", "ghcr.io/org/server:tag\nBAD=1", "--privileged", "docker.io/org/server:tag"} {
		if imageReference.MatchString(value) {
			t.Fatal(value)
		}
	}
	for _, value := range []string{"ghcr.io/org/server:v0.3.1", "ghcr.io/org/server@sha256:" + strings.Repeat("a", 64)} {
		if !imageReference.MatchString(value) {
			t.Fatal(value)
		}
	}
}

func TestInterruptedUninstallAcceptsMissingOwnedUnitsButNotChangedFiles(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t)}
	binary := filepath.Join(m.base(), "program")
	if err := m.write(binary, []byte("owned"), 0755); err != nil {
		t.Fatal(err)
	}
	unit := m.path("/etc/systemd/system/netgo-server.service")
	state := Installation{Owner: Owner, Role: "server", Status: "uninstalling", Files: map[string]string{binary: digest([]byte("owned")), unit: digest([]byte("unit"))}, Links: map[string]string{m.path("/usr/local/bin/ng"): binary}}
	if err := m.verifyInstalled(state); err != nil {
		t.Fatal("interrupted uninstall cannot resume", err)
	}
	if err := os.WriteFile(binary, []byte("changed"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := m.verifyInstalled(state); err == nil {
		t.Fatal("modified retained binary ignored")
	}
}

func TestNetworkRecordFromPreviousBootDoesNotBlockRecovery(t *testing.T) {
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		if name != "ip" {
			return nil, errors.New("unexpected network mutation")
		}
		for _, arg := range args {
			if arg == "del" || arg == "add" {
				return nil, errors.New("old kernel state must not be mutated")
			}
		}
		return []byte("[]"), nil
	}}
	if err := m.write(m.path("/proc/sys/kernel/random/boot_id"), []byte("new-boot"), 0600); err != nil {
		t.Fatal(err)
	}
	statePath := filepath.Join(m.etc(), "bypass-network.json")
	if err := m.json(statePath, NetworkSpec{Owner: Owner, BootID: "old-boot"}); err != nil {
		t.Fatal(err)
	}
	if err := m.NetworkRemove(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(statePath); !os.IsNotExist(err) {
		t.Fatal("stale boot record retained", err)
	}
}

func TestContainerStopRemovesHostRulesBeforeRestoringMetadata(t *testing.T) {
	var calls []string
	m := Manager{Role: "server", Root: physicalTemp(t), Run: func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		calls = append(calls, name+" "+strings.Join(args, " "))
		if name == "docker" {
			return nil, nil
		}
		if name == "nft" {
			return nil, errors.New("table absent")
		}
		if name == "ip" {
			return []byte("[]"), nil
		}
		return nil, errors.New("unexpected command")
	}}
	if err := m.saveInstallation(Installation{Owner: Owner, Role: "server", Runtime: "compose"}); err != nil {
		t.Fatal(err)
	}
	if err := m.stopContainerServices(); err != nil {
		t.Fatal(err)
	}
	if len(calls) < 4 || !strings.HasPrefix(calls[0], "docker ") || !strings.HasSuffix(calls[0], " stop") || !strings.HasPrefix(calls[1], "nft ") {
		t.Fatal(calls)
	}
	path := filepath.Join(m.etc(), "bypass-network.json")
	if err := m.json(path, NetworkSpec{Owner: Owner}); err != nil {
		t.Fatal(err)
	}
	if err := m.resetRestoredNetwork(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("stale restored ownership not cleared", err)
	}
	if err := m.json(path, NetworkSpec{Owner: Owner}); err != nil {
		t.Fatal(err)
	}
	m.Run = func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
		return []byte(`[{"priority":19177,"table":19177,"iif":"foreign","protocol":"99","src":"all"}]`), nil
	}
	if err := m.resetRestoredNetwork(); err == nil {
		t.Fatal("foreign kernel state discarded")
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatal("ownership removed on failed verification", err)
	}
}
