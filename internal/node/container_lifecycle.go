package node

import (
	"errors"
	"netgo/internal/serviceplan"
	"os"
	"path/filepath"
)

// Host rules live outside Compose. Remove them while their current ownership
// metadata still exists, before restoring any earlier configuration snapshot.
func (m Manager) stopContainerServices() error {
	if _, err := m.compose("stop"); err != nil {
		return err
	}
	if err := m.service("stop", "netgo-relay-redirect"); err != nil {
		return err
	}
	return m.service("stop", "netgo-bypass")
}

func (m Manager) startContainerServices(independent []string) error {
	if err := m.StartServer(); err != nil {
		return err
	}
	for _, unit := range independent {
		if serviceplan.Independent(unit) {
			if err := m.service("start", unit); err != nil {
				return err
			}
		}
	}
	return nil
}

func (m Manager) independentServices() []string {
	var active []string
	for _, unit := range serviceplan.All() {
		if serviceplan.Independent(unit) && m.active(unit) {
			active = append(active, unit)
		}
	}
	return active
}

// Kernel state was removed before restoration. A snapshot may contain a record
// of those former rules; prove the reserved table is empty before discarding it.
func (m Manager) resetRestoredNetwork() error {
	if err := m.inspectNetwork(nil); err != nil {
		return err
	}
	path := filepath.Join(m.etc(), "bypass-network.json")
	var previous NetworkSpec
	if err := readJSON(path, &previous); os.IsNotExist(err) {
		return nil
	} else if err != nil {
		return err
	}
	if previous.Owner != Owner {
		return errors.New("未知旁路由归属记录")
	}
	return os.Remove(path)
}
