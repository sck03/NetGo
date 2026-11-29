package node

import (
	"errors"
	"fmt"
	"golang.org/x/term"
	"netgo/internal/backup"
	"netgo/internal/securefile"
	"os"
	"path/filepath"
	"strings"
	"time"
)

type containerJournal struct {
	Previous    Installation `json:"previous_installation"`
	Environment string       `json:"previous_env"`
	Compose     []byte       `json:"previous_compose"`
	Snapshot    string       `json:"snapshot"`
	CLI         string       `json:"previous_cli"`
}

type containerRelease struct {
	Image    string `json:"image"`
	Snapshot string `json:"snapshot"`
}

// Image changes are serialized by Main's installation lock. Both versions must
// have the exact current protocol/schema. A snapshot is taken after all writers
// stop, and is restored together with the previous image on rollback.
func (m Manager) ChangeContainer(action, image, output string) error {
	state, err := m.installation()
	if err != nil {
		return err
	}
	if state.Runtime != "compose" || (state.Status != "installed" && state.Status != "active") {
		return errors.New("需要已安装的容器服务")
	}
	if err = m.verifyInstalled(state); err != nil {
		return err
	}
	journal := filepath.Join(m.base(), "container-transaction.json")
	if _, err = os.Lstat(journal); !os.IsNotExist(err) {
		return errors.New("存在未完成的容器事务，请保留现场并按运维文档恢复")
	}
	previousFile := filepath.Join(m.base(), "container-previous.json")
	var previous containerRelease
	if action == "container-rollback" {
		if err = readJSON(previousFile, &previous); err != nil {
			return err
		}
		image = previous.Image
	} else if output == "" {
		return errors.New("升级需要 --output 加密一致性备份路径")
	}
	if action == "container-upgrade" {
		output, err = filepath.Abs(output)
		if err != nil {
			return err
		}
		if err = noLinks(output); err != nil {
			return err
		}
		if _, err = os.Lstat(output); !os.IsNotExist(err) {
			return errors.New("备份输出路径已存在")
		}
		if _, err = os.Stat(filepath.Dir(output)); err != nil {
			return err
		}
	}
	pinned, err := m.resolveImage(image)
	if err != nil {
		return err
	}
	temporary, err := os.MkdirTemp("", "netgo-container-release-")
	if err != nil {
		return err
	}
	staged := filepath.Join(temporary, "netgoctl")
	defer os.Remove(temporary)
	defer os.Remove(staged)
	defer os.Remove(staged + ".compose.yml")
	if err = m.imageCLI(pinned, staged); err != nil {
		return err
	}
	nextCompose, err := os.ReadFile(staged + ".compose.yml")
	if err != nil {
		return err
	}
	oldEnv, err := os.ReadFile(filepath.Join(m.base(), "container.env"))
	if err != nil {
		return err
	}
	oldCompose, err := os.ReadFile(filepath.Join(m.base(), "compose.yml"))
	if err != nil {
		return err
	}
	m.print("一致性备份密码（至少 12 字节；回滚使用原备份密码）：")
	password, err := term.ReadPassword(int(os.Stdin.Fd()))
	if err != nil {
		return err
	}
	defer clear(password)
	if len(password) < 12 {
		return errors.New("备份密码至少 12 字节")
	}
	var restore []byte
	if action == "container-rollback" {
		encrypted, e := os.ReadFile(previous.Snapshot)
		if e != nil {
			return e
		}
		restore, err = backup.Decrypt(encrypted, password)
		clear(encrypted)
		if err != nil {
			return err
		}
		defer clear(restore)
	}
	if _, err = m.compose("stop"); err != nil {
		return err
	}
	prepared := false
	defer func() {
		if !prepared {
			if e := m.StartServer(); e == nil {
				_ = os.Remove(journal)
			}
		}
	}()
	roots := []string{m.etc(), m.path("/var/lib/netgo"), m.path("/var/lib/netbird-server"), m.path("/var/lib/netgo-router"), m.path("/var/lib/netgo-caddy")}
	plain, err := backup.Archive(roots)
	if err != nil {
		return err
	}
	defer clear(plain)
	snapshot := output
	if action == "container-rollback" {
		snapshot = filepath.Join(m.base(), fmt.Sprintf("container-rollback-%d.enc", time.Now().UnixNano()))
	}
	{
		sealed, e := backup.Encrypt(plain, password)
		if e != nil {
			return e
		}
		defer clear(sealed)
		if err = securefile.Create(snapshot, sealed, 0600); err != nil {
			return err
		}
	}
	previousCLI := filepath.Join(m.base(), "container-recovery-netgoctl")
	currentCLI := filepath.Join(m.base(), "container/netgoctl")
	oldBinary, err := os.ReadFile(currentCLI)
	if err != nil {
		return err
	}
	if err = securefile.Write(previousCLI, oldBinary, 0700); err != nil {
		return err
	}
	if err = m.json(journal, containerJournal{Previous: state, Environment: string(oldEnv), Compose: oldCompose, Snapshot: snapshot, CLI: previousCLI}); err != nil {
		return err
	}
	prepared = true
	apply := func(environment, compose []byte) error {
		for path, data := range map[string][]byte{filepath.Join(m.base(), "container.env"): environment, filepath.Join(m.base(), "compose.yml"): compose} {
			if err = m.write(path, data, 0600); err != nil {
				return err
			}
			state.Files[path] = digest(data)
		}
		return m.saveInstallation(state)
	}
	recoverOld := func(cause error) error {
		_, stopErr := m.compose("stop")
		if stopErr != nil {
			return errors.Join(cause, stopErr)
		}
		restoreErr := m.restoreContainerData(plain, roots)
		applyErr := apply(oldEnv, oldCompose)
		var startErr error
		if restoreErr == nil && applyErr == nil {
			startErr = m.StartServer()
		} else {
			startErr = errors.New("恢复未完成，服务保持停止")
		}
		if restoreErr == nil && applyErr == nil && startErr == nil {
			_ = os.Remove(journal)
		}
		return errors.Join(cause, restoreErr, applyErr, startErr)
	}
	if restore != nil {
		if err = m.restoreContainerData(restore, roots); err != nil {
			return recoverOld(err)
		}
	}
	// Compose and the CLI come from the same verified image as the new services.
	if err = apply([]byte("NETGO_IMAGE="+pinned+"\n"), nextCompose); err != nil {
		return recoverOld(err)
	}
	if err = m.StartServer(); err != nil {
		return recoverOld(err)
	}
	c, err := m.config()
	if err != nil {
		return recoverOld(err)
	}
	if err = wait("容器就绪", func() error { return ContainerProbe(c) }); err != nil {
		return recoverOld(err)
	}
	binary, err := os.ReadFile(staged)
	if err != nil {
		return recoverOld(err)
	}
	target := filepath.Join(m.base(), "container/netgoctl")
	if err = securefile.Write(target, binary, 0755); err != nil {
		return recoverOld(err)
	}
	state.Files[target] = digest(binary)
	if err = m.saveInstallation(state); err != nil {
		return err
	}
	if action == "container-upgrade" {
		oldImage := strings.TrimSpace(strings.TrimPrefix(string(oldEnv), "NETGO_IMAGE="))
		if err = m.json(previousFile, containerRelease{Image: oldImage, Snapshot: output}); err != nil {
			return err
		}
	}
	if err = os.Remove(journal); err != nil {
		return err
	}
	return os.Remove(previousCLI)
}

// RecoverContainer restores the last durable pre-change snapshot after a power
// loss or incomplete activation. It never guesses a version from mutable tags.
func (m Manager) RecoverContainer() error {
	path := filepath.Join(m.base(), "container-transaction.json")
	var journal containerJournal
	if err := readJSON(path, &journal); err != nil {
		return err
	}
	if journal.Previous.Owner != Owner || journal.Previous.Role != "server" || journal.Previous.Runtime != "compose" || journal.CLI != filepath.Join(m.base(), "container-recovery-netgoctl") {
		return errors.New("容器恢复记录归属不匹配")
	}
	m.print("恢复备份密码：")
	password, err := term.ReadPassword(int(os.Stdin.Fd()))
	if err != nil {
		return err
	}
	defer clear(password)
	encrypted, err := os.ReadFile(journal.Snapshot)
	if err != nil {
		return err
	}
	defer clear(encrypted)
	plain, err := backup.Decrypt(encrypted, password)
	if err != nil {
		return err
	}
	defer clear(plain)
	binary, err := os.ReadFile(journal.CLI)
	if err != nil {
		return err
	}
	target := filepath.Join(m.base(), "container/netgoctl")
	if digest(binary) != journal.Previous.Files[target] {
		return errors.New("恢复程序摘要不匹配")
	}
	if _, err = m.compose("stop"); err != nil {
		return err
	}
	roots := []string{m.etc(), m.path("/var/lib/netgo"), m.path("/var/lib/netbird-server"), m.path("/var/lib/netgo-router"), m.path("/var/lib/netgo-caddy")}
	if err = m.restoreContainerData(plain, roots); err != nil {
		return err
	}
	if err = m.write(filepath.Join(m.base(), "container.env"), []byte(journal.Environment), 0600); err != nil {
		return err
	}
	if err = m.write(filepath.Join(m.base(), "compose.yml"), journal.Compose, 0600); err != nil {
		return err
	}
	if err = securefile.Write(target, binary, 0755); err != nil {
		return err
	}
	if err = m.saveInstallation(journal.Previous); err != nil {
		return err
	}
	if err = m.StartServer(); err != nil {
		return err
	}
	if err = os.Remove(path); err != nil {
		return err
	}
	return os.Remove(journal.CLI)
}
