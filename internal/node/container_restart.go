package node

import (
	"maps"
	"os"
	"path/filepath"
)

// Every step is restartable from the retained uninstalled record. Validate all
// paths before creating anything, and accept only our exact links/unit on retry.
func (m Manager) restoreContainer(state Installation) (Installation, error) {
	unit := m.path("/etc/systemd/system/netgo-container.service")
	state.Files = maps.Clone(state.Files)
	if state.Files == nil {
		state.Files = make(map[string]string)
	}
	state.Files[unit] = digest([]byte(containerBootUnit))
	check := state
	check.Status = "uninstalling" // Existing ownership rules permit missing units/shortcuts.
	if err := m.verifyInstalled(check); err != nil {
		return state, err
	}
	for path := range state.Links {
		if err := noLinks(filepath.Dir(path)); err != nil {
			return state, err
		}
	}
	for path, target := range state.Links {
		if _, err := os.Lstat(path); os.IsNotExist(err) {
			if err = os.Symlink(target, path); err != nil {
				return state, err
			}
		} else if err != nil {
			return state, err
		}
	}
	if _, err := os.Lstat(unit); os.IsNotExist(err) {
		if err = m.write(unit, []byte(containerBootUnit), 0644); err != nil {
			return state, err
		}
	} else if err != nil {
		return state, err
	}
	if err := m.verifyInstalled(state); err != nil {
		return state, err
	}
	if _, err := m.execute(nil, "systemctl", "daemon-reload"); err != nil {
		return state, err
	}
	if _, err := m.execute(nil, "systemctl", "enable", "netgo-container"); err != nil {
		return state, err
	}
	state.Status = "installed"
	return state, m.saveInstallation(state)
}
