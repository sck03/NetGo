package node

import (
	"encoding/json"
	"errors"
	"netgo/internal/model"
	"netgo/internal/platform"
	"netgo/internal/securefile"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
)

var imageReference = regexp.MustCompile(`^ghcr\.io/[a-z0-9][a-z0-9._/-]*(?::[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|@sha256:[a-f0-9]{64})$`)

func (m Manager) resolveImage(image string) (string, error) {
	if !imageReference.MatchString(image) {
		return "", errors.New("需要 ghcr.io 仓库的明确镜像版本或 sha256 摘要")
	}
	if _, err := m.command("docker", "pull", image); err != nil {
		return "", err
	}
	raw, err := m.command("docker", "image", "inspect", "--format", "{{index .RepoDigests 0}}", image)
	if err != nil {
		return "", err
	}
	pinned := strings.TrimSpace(string(raw))
	if !imageReference.MatchString(pinned) || !strings.Contains(pinned, "@sha256:") {
		return "", errors.New("镜像缺少不可变摘要")
	}
	return pinned, nil
}

func (m Manager) imageCLI(image, target string) error {
	raw, err := m.command("docker", "create", image)
	if err != nil {
		return err
	}
	id := strings.TrimSpace(string(raw))
	defer m.command("docker", "rm", id)
	if _, err = m.command("docker", "cp", id+":/opt/netgo/current/netgoctl", target); err != nil {
		return err
	}
	if _, err = m.command("docker", "cp", id+":/opt/netgo/compose.yml", target+".compose.yml"); err != nil {
		return err
	}
	if err = platform.VerifyELF(target, runtime.GOARCH); err != nil {
		return err
	}
	if err = os.Chmod(target, 0755); err != nil {
		return err
	}
	version, err := m.command(target, "version")
	if err != nil {
		return err
	}
	var manifest struct{ Protocol, Schema int }
	if json.Unmarshal(version, &manifest) != nil || manifest.Protocol != model.Protocol || manifest.Schema != model.Schema {
		return errors.New("容器版本与安装器协议或数据库不兼容")
	}
	return nil
}

const containerBootUnit = `[Unit]
Description=NetGo container host network and services
Requires=docker.service
After=docker.service network-online.target
Wants=network-online.target
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/opt/netgo/container/netgoctl server container-start
ExecStop=/opt/netgo/container/netgoctl server container-stop
TimeoutStartSec=300
[Install]
WantedBy=multi-user.target
`

func (m Manager) InstallContainer(image string) error {
	if m.Role != "server" {
		return errors.New("容器版仅支持服务端")
	}
	if old, err := m.installation(); err == nil && old.Runtime == "compose" && old.Status == "failed" {
		if err = m.recoverFailedInstallation(old); err != nil {
			return err
		}
	}
	if old, err := m.installation(); err == nil {
		if old.Runtime != "compose" {
			return errors.New("已有 systemd 安装，请在独立主机部署容器版")
		}
		if old.Status == "uninstalled" {
			return m.ContainerStart()
		}
		if err = m.verifyInstalled(old); err != nil {
			return err
		}
		_, err = m.execute(nil, "systemctl", "enable", "netgo-container")
		return err
	}
	if entries, err := os.ReadDir(m.base()); err == nil {
		for _, entry := range entries {
			if entry.Name() != ".install.lock" && entry.Name() != "command-error.txt" {
				return errors.New("安装目录存在未识别文件")
			}
		}
	}
	if _, err := m.command("docker", "compose", "version"); err != nil {
		return err
	}
	if err := m.dependencies(); err != nil {
		return err
	}
	pinned, err := m.resolveImage(image)
	if err != nil {
		return err
	}
	temporary, err := os.MkdirTemp("", "netgo-container-")
	if err != nil {
		return err
	}
	// Only the single extracted file and its private temporary directory are removed.
	staged := filepath.Join(temporary, "netgoctl")
	defer os.Remove(temporary)
	defer os.Remove(staged)
	defer os.Remove(staged + ".compose.yml")
	if err = m.imageCLI(pinned, staged); err != nil {
		return err
	}
	compose, err := os.ReadFile(staged + ".compose.yml")
	if err != nil {
		return err
	}
	target := filepath.Join(m.base(), "container", "netgoctl")
	unit := m.path("/etc/systemd/system/netgo-container.service")
	for _, path := range []string{unit, m.path("/usr/local/bin/ng"), m.path("/usr/local/bin/netgo-serverctl")} {
		if _, e := os.Lstat(path); !os.IsNotExist(e) {
			return errors.New("受管安装路径已存在：" + path)
		}
	}
	state := Installation{Owner: Owner, Role: m.Role, Runtime: "compose", Status: "installed", Files: map[string]string{}, Links: map[string]string{}, Units: append(append([]string{}, ServerUnits...), "netgo-frpc", "netgo-haproxy", "netgo-ddns", "netgo-relay-redirect")}
	state.Status = "failed"
	state.Files[target], err = sha(staged)
	if err != nil {
		return err
	}
	for path, data := range map[string][]byte{filepath.Join(m.base(), "compose.yml"): compose, filepath.Join(m.base(), "container.env"): []byte("NETGO_IMAGE=" + pinned + "\n"), unit: []byte(containerBootUnit)} {
		state.Files[path] = digest(data)
	}
	for _, name := range []string{"ng", "netgo-serverctl"} {
		state.Links[m.path("/usr/local/bin/"+name)] = target
	}
	if err = m.saveInstallation(state); err != nil {
		return err
	}
	if err = os.MkdirAll(filepath.Dir(target), 0755); err != nil {
		return err
	}
	input, err := os.Open(staged)
	if err != nil {
		return err
	}
	err = securefile.CreateFrom(target, input, 0755)
	err = errors.Join(err, input.Close())
	if err != nil {
		return err
	}
	state.Files[target], err = sha(target)
	if err != nil {
		return err
	}
	for path, b := range map[string][]byte{filepath.Join(m.base(), "compose.yml"): compose, filepath.Join(m.base(), "container.env"): []byte("NETGO_IMAGE=" + pinned + "\n"), unit: []byte(containerBootUnit)} {
		mode := os.FileMode(0600)
		if path == unit {
			mode = 0644
		}
		if err = m.write(path, b, mode); err != nil {
			return err
		}
		state.Files[path] = digest(b)
	}
	for _, name := range []string{"ng", "netgo-serverctl"} {
		link := m.path("/usr/local/bin/" + name)
		if err = os.MkdirAll(filepath.Dir(link), 0755); err != nil {
			return err
		}
		if err = os.Symlink(target, link); err != nil {
			return err
		}
		state.Links[link] = target
	}
	if err = m.saveInstallation(state); err != nil {
		return err
	}
	for _, path := range []string{"/var/lib/netbird-server", "/var/lib/netgo-caddy", "/var/lib/netgo", "/var/lib/netgo-router"} {
		if err = m.dataDirectory(m.path(path), "netgo"); err != nil {
			return err
		}
	}
	state.Status = "installed"
	if err = m.saveInstallation(state); err != nil {
		return err
	}
	if _, err = m.execute(nil, "systemctl", "daemon-reload"); err != nil {
		return err
	}
	if _, err = m.execute(nil, "systemctl", "enable", "netgo-container"); err != nil {
		return err
	}
	m.print("容器程序已安装，镜像已固定摘要：%s。使用 ng 完成首次配置。", pinned)
	return nil
}

func (m Manager) ContainerStart() error {
	state, err := m.installation()
	if err != nil {
		return err
	}
	if state.Runtime != "compose" {
		return errors.New("不是容器安装")
	}
	if state.Status == "uninstalled" {
		for path, target := range state.Links {
			if _, err = os.Lstat(path); !os.IsNotExist(err) {
				return errors.New("快捷命令被其他程序使用")
			}
			if err = os.Symlink(target, path); err != nil {
				return err
			}
		}
		path := m.path("/etc/systemd/system/netgo-container.service")
		if _, err = os.Lstat(path); !os.IsNotExist(err) {
			return errors.New("主机启动单元路径已存在")
		}
		if err = m.write(path, []byte(containerBootUnit), 0644); err != nil {
			return err
		}
		state.Files[path] = digest([]byte(containerBootUnit))
		state.Status = "installed"
		if err = m.saveInstallation(state); err != nil {
			return err
		}
		if _, err = m.execute(nil, "systemctl", "daemon-reload"); err != nil {
			return err
		}
		if _, err = m.execute(nil, "systemctl", "enable", "netgo-container"); err != nil {
			return err
		}
	}
	if err = m.verifyInstalled(state); err != nil {
		return err
	}
	if err = m.containerRuntimeDirectories(); err != nil {
		return err
	}
	for _, path := range []string{"/var/lib/netbird-server", "/var/lib/netgo-caddy", "/var/lib/netgo", "/var/lib/netgo-router"} {
		if err = m.dataDirectory(m.path(path), "netgo"); err != nil {
			return err
		}
	}
	if _, err = os.Stat(filepath.Join(m.etc(), "setup.json")); os.IsNotExist(err) {
		m.print("程序已恢复，使用 ng 完成首次配置。")
		return nil
	}
	return m.StartServer()
}

func (m Manager) containerRuntimeDirectories() error {
	for _, path := range []string{"/run/netgo-router", "/run/netgo-helper"} {
		path = m.path(path)
		if err := noLinks(path); err != nil {
			return err
		}
		if err := os.MkdirAll(path, 0750); err != nil {
			return err
		}
		if err := os.Chmod(path, 0750); err != nil {
			return err
		}
		if m.Root == "" {
			if err := os.Chown(path, 0, 991); err != nil {
				return err
			}
		}
	}
	return nil
}
