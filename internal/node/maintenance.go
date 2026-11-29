package node

import (
	"context"
	"errors"
	"netgo/internal/operations"
	"netgo/internal/site"
	"path/filepath"
)

// Maintenance entrypoints share the installer lock and service runtime with the
// menu. Callers never need to know whether a service uses systemd or Compose.
func (m Manager) ResetPassword(ctx context.Context, config, userID string, password []byte) error {
	unlock, err := lock(filepath.Join(m.base(), ".install.lock"))
	if err != nil {
		return err
	}
	defer unlock()
	transaction := operations.PasswordTransaction{}
	transaction.Run = func(_ context.Context, name string, args ...string) error {
		_, err := m.command(name, args...)
		return err
	}
	if m.container() {
		transaction.Active = func(_ context.Context, name string) (bool, error) {
			b, err := m.compose("ps", "--status", "running", "--quiet", name)
			return len(b) > 0, err
		}
	}
	transaction.Change = func(_ context.Context, path, email string, password []byte) error {
		_, err := m.commandInput(password, "runuser", "-u", "netgo", "--", "/opt/netgo/upstream/netbird-server", "--config", filepath.Join(filepath.Dir(path), "netbird.yaml"), "admin", "user", "change-password", "--email", email, "--password-file", "-")
		return err
	}
	return transaction.Reset(ctx, config, userID, password)
}

func (m Manager) ApplyConfiguration(path string, next site.Config) error {
	if filepath.Clean(path) != filepath.Join(m.etc(), "site.json") {
		return errors.New("配置激活仅支持受管站点路径")
	}
	unlock, err := lock(filepath.Join(m.base(), ".install.lock"))
	if err != nil {
		return err
	}
	defer unlock()
	return m.ApplyServerConfig(next, nil)
}
