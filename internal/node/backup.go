package node

import (
	"errors"
	"fmt"
	"netgo/internal/backup"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

// backupRuntime fails closed on unreadable or foreign installation metadata.
func (m Manager) backupRuntime() (string, error) {
	state, err := m.installation()
	if err != nil {
		return "", err
	}
	if state.Owner != Owner || state.Role != "server" {
		return "", errors.New("unknown backup installation ownership")
	}
	switch state.Runtime {
	case "", "systemd":
		return "systemd", nil
	case "compose":
		return "compose", nil
	default:
		return "", errors.New("unsupported backup runtime")
	}
}

func (m Manager) dataRoots(runtime string) []string {
	roots := []string{m.etc(), m.path("/var/lib/netgo"), m.path("/var/lib/netbird-server"), m.path("/var/lib/netgo-router")}
	if _, err := os.Stat(m.path("/var/lib/netgo-caddy")); runtime == "compose" || !os.IsNotExist(err) {
		roots = append(roots, m.path("/var/lib/netgo-caddy"))
	}
	return roots
}

func (m Manager) requireBackupStopped(runtime string) error {
	if runtime == "compose" {
		// Inspect the whole project, including one-off maintenance containers.
		out, err := m.compose("ps", "--all", "--format", "{{.State}}")
		if err != nil {
			return err
		}
		for _, state := range strings.Fields(string(out)) {
			if state != "exited" && state != "created" {
				return errors.New("stop all NetGo containers before a consistent backup")
			}
		}
		return nil
	}
	for _, unit := range []string{"netgo-server", "netbird-server", "netgo-router", "netbird", "netgo-caddy", "netgo-ddns"} {
		out, err := m.execute(nil, "systemctl", "is-active", unit)
		// systemctl uses 3 for inactive and 4 for an absent optional unit.
		// Do not confuse query/permission failures with a stopped writer.
		var exit *exec.ExitError
		if err != nil && !(errors.As(err, &exit) && (exit.ExitCode() == 3 || exit.ExitCode() == 4)) {
			return err
		}
		switch strings.TrimSpace(string(out)) {
		case "inactive", "failed", "unknown":
		default:
			return fmt.Errorf("stop %s before a consistent backup", unit)
		}
	}
	return nil
}

// createSnapshot is shared by manual backups and release transactions. The
// caller holds the maintenance lock; release flows own stopping/restarting.
func (m Manager) createSnapshot(output string, password []byte) error {
	runtime, err := m.backupRuntime()
	if err != nil {
		return err
	}
	if err = m.requireBackupStopped(runtime); err != nil {
		return err
	}
	return backup.Create(output, m.dataRoots(runtime), password)
}

func (m Manager) Backup(output string, password []byte) error {
	unlock, err := lock(filepath.Join(m.base(), ".install.lock"))
	if err != nil {
		return err
	}
	defer unlock()
	return m.createSnapshot(output, password)
}
