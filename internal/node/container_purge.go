package node

import (
	"errors"
	"os"
	"path/filepath"
)

// PurgeContainerData is only reached after explicit --yes --purge. Validate all
// roots before deleting any, and never follow a link or remove recovery copies.
func (m Manager) PurgeContainerData() error {
	state, err := m.installation()
	if err != nil {
		return err
	}
	if state.Runtime != "compose" || state.Status != "uninstalled" {
		return errors.New("仅支持已卸载容器实例的数据清理")
	}
	roots := []string{m.path("/var/lib/netgo"), m.path("/var/lib/netbird-server"), m.path("/var/lib/netgo-router"), m.path("/var/lib/netgo-caddy")}
	for _, root := range roots {
		if _, err = os.Lstat(root); os.IsNotExist(err) {
			continue
		}
		if err = noLinks(root); err != nil {
			return err
		}
		marker, e := os.ReadFile(filepath.Join(root, ".owner"))
		if e != nil || string(marker) != Owner {
			return errors.New("数据目录缺少本站点归属标记：" + root)
		}
	}
	var setup SetupState
	if _, err = os.Lstat(m.etc()); !os.IsNotExist(err) {
		if err = readJSON(filepath.Join(m.etc(), "setup.json"), &setup); err != nil || setup.Owner != Owner {
			return errors.New("配置目录归属不明确，保留现场")
		}
		roots = append(roots, m.etc())
	}
	for _, root := range roots {
		if err = noLinks(root); err != nil {
			return err
		}
		if _, err = os.Lstat(root); os.IsNotExist(err) {
			continue
		}
		if err = filepath.WalkDir(root, func(_ string, d os.DirEntry, e error) error {
			if e != nil {
				return e
			}
			if d.Type()&os.ModeSymlink != 0 {
				return errors.New("数据目录含符号链接，保留现场")
			}
			return nil
		}); err != nil {
			return err
		}
	}
	for _, root := range roots {
		if err = os.RemoveAll(root); err != nil {
			return err
		}
	}
	// The installer and encrypted recovery snapshots remain available for audit.
	m.print("容器实例配置、证书和数据库已清理；镜像、安装器及恢复备份保留。")
	return nil
}
