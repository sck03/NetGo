package node

import (
	"context"
	"errors"
	"golang.org/x/term"
	"netgo/internal/backup"
	"netgo/internal/operations"
	"netgo/internal/securefile"
	"os"
	"path/filepath"
	"time"
)

// ChangeRelease keeps installer ownership and the transactional release link in sync.
func (m Manager) ChangeRelease(action, source, digest, output, config string) error {
	if m.container() {
		return errors.New("容器版本请使用 ng container-upgrade --image 或 ng container-rollback")
	}
	state, err := m.installation()
	if err != nil {
		return err
	}
	if state.Status == "uninstalled" || state.Status == "uninstalling" {
		return errors.New("请先恢复安装")
	}
	if err = m.verifyInstalled(state); err != nil {
		return err
	}
	tx := operations.ReleaseTransaction{Root: m.base(), ConfigPath: config, Activated: func(target string) error {
		for _, name := range append(append([]string{}, operations.Products...), "release.json", "SHA256SUMS") {
			path := filepath.Join(target, name)
			hash, err := sha(path)
			if err != nil {
				return err
			}
			state.Files[path] = hash
		}
		state.Links[filepath.Join(m.base(), "current")] = target
		return m.saveInstallation(state)
	}}
	if action == "upgrade" {
		if source == "" || output == "" {
			return errors.New("需要 --input 程序目录 --sha256 可信清单摘要 --output 加密备份路径")
		}
		if _, err = operations.Verify(source, digest); err != nil {
			return err
		}
		if _, err = os.Lstat(output); !os.IsNotExist(err) {
			return errors.New("备份输出已存在")
		}
		m.print("备份密码（至少 12 字节）：")
		password, err := term.ReadPassword(int(os.Stdin.Fd()))
		if err != nil {
			return err
		}
		defer clear(password)
		if len(password) < 12 {
			return errors.New("备份密码至少 12 字节")
		}
		tx.Snapshot = func(context.Context) (string, error) {
			plain, err := backup.Archive([]string{m.etc(), m.path("/var/lib/netgo"), m.path("/var/lib/netbird-server"), m.path("/var/lib/netgo-router")})
			if err != nil {
				return "", err
			}
			defer clear(plain)
			sealed, err := backup.Encrypt(plain, password)
			if err != nil {
				return "", err
			}
			defer clear(sealed)
			return output, securefile.Create(output, sealed, 0600)
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Minute)
	defer cancel()
	if action == "upgrade" {
		return tx.Upgrade(ctx, source, digest)
	}
	return tx.Rollback(ctx)
}
