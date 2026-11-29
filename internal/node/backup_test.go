package node

import (
	"context"
	"errors"
	"netgo/internal/backup"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestSnapshotRejectsRunningOrUnknownWriters(t *testing.T) {
	for _, runtime := range []string{"systemd", "compose"} {
		t.Run(runtime, func(t *testing.T) {
			state := "running"
			m := Manager{Role: "server", Root: t.TempDir()}
			m.Run = func(_ context.Context, name string, args []string, _ []byte, _ []string) ([]byte, error) {
				if runtime == "compose" {
					if name != "docker" || !strings.Contains(strings.Join(args, " "), "ps --all") {
						t.Fatalf("runtime bypass: %s %v", name, args)
					}
				} else if name != "systemctl" || args[0] != "is-active" {
					t.Fatalf("unchecked status: %s %v", name, args)
				}
				if state == "error" {
					return nil, errors.New("status unavailable")
				}
				return []byte(state), nil
			}
			if err := m.saveInstallation(Installation{Owner: Owner, Role: "server", Runtime: runtime}); err != nil {
				t.Fatal(err)
			}
			for _, root := range m.dataRoots(runtime) {
				if err := os.MkdirAll(root, 0700); err != nil {
					t.Fatal(err)
				}
			}
			output := filepath.Join(t.TempDir(), "snapshot.enc")
			for _, state = range []string{"running", "restarting", "paused", "error", "unexpected"} {
				if err := m.createSnapshot(output, []byte("test-password-long")); err == nil {
					t.Fatalf("accepted %s", state)
				}
				if _, err := os.Stat(output); !os.IsNotExist(err) {
					t.Fatal("published unsafe snapshot")
				}
			}
			state = "inactive"
			if runtime == "compose" {
				state = "exited\ncreated\n"
			}
			if err := m.createSnapshot(output, []byte("test-password-long")); err != nil {
				t.Fatal(err)
			}
			plain, err := backup.Read(output, []byte("test-password-long"))
			if err != nil {
				t.Fatal(err)
			}
			defer clear(plain)
			if err := backup.Restore(plain, filepath.Join(t.TempDir(), "restored")); err != nil {
				t.Fatal(err)
			}
			if runtime == "compose" && len(m.dataRoots(runtime)) != 5 {
				t.Fatal("missing container certificate state")
			}
		})
	}
}

func TestBackupRejectsUnreadableOrUnknownRuntime(t *testing.T) {
	m := Manager{Role: "server", Root: t.TempDir()}
	if _, err := m.backupRuntime(); err == nil {
		t.Fatal("missing installation metadata accepted")
	}
	for _, state := range []Installation{{Owner: "foreign", Role: "server"}, {Owner: Owner, Role: "server", Runtime: "unknown"}} {
		if err := m.saveInstallation(state); err != nil {
			t.Fatal(err)
		}
		if _, err := m.backupRuntime(); err == nil {
			t.Fatal("guessed runtime")
		}
	}
	if err := os.WriteFile(filepath.Join(m.base(), "installation.json"), []byte("broken"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := m.backupRuntime(); err == nil {
		t.Fatal("ignored corrupt runtime metadata")
	}
}
