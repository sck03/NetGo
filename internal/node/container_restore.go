package node

import (
	"errors"
	"fmt"
	"netgo/internal/backup"
	"netgo/internal/securefile"
	"os"
	"path/filepath"
	"time"
)

func (m Manager) restoreContainerData(plain []byte, roots []string) error {
	stage := filepath.Join(m.base(), fmt.Sprintf("restore-%d", time.Now().UnixNano()))
	if err := backup.Restore(plain, stage); err != nil {
		return err
	}
	var manifest struct {
		Roots map[string]string `json:"archive_root_map"`
	}
	if err := readJSON(filepath.Join(stage, "manifest.json"), &manifest); err != nil {
		return err
	}
	if len(manifest.Roots) != len(roots) {
		return errors.New("备份目录数量不匹配")
	}
	for index, root := range roots {
		if manifest.Roots[fmt.Sprintf("root-%03d", index)] != root {
			return errors.New("备份不属于本站点数据目录")
		}
		if err := noLinks(root); err != nil {
			return err
		}
	}
	next := make([]string, len(roots))
	retained := make([]string, len(roots))
	// Prepare every directory on its destination filesystem before replacing any
	// live data. This also supports separate /etc, /var and /opt filesystems.
	for index, root := range roots {
		var err error
		next[index], err = os.MkdirTemp(filepath.Dir(root), ".netgo-restore-")
		if err != nil {
			return err
		}
		if err = copyTree(filepath.Join(stage, fmt.Sprintf("root-%03d", index)), next[index]); err != nil {
			return err
		}
		if err = m.restorePermissions(index, next[index]); err != nil {
			return err
		}
	}
	rollback := func(cause error, changed int) error {
		for index := changed - 1; index >= 0; index-- {
			if err := os.Rename(roots[index], next[index]); err != nil {
				return errors.Join(cause, err)
			}
			if err := os.Rename(retained[index], roots[index]); err != nil {
				return errors.Join(cause, err)
			}
		}
		return cause
	}
	for index, root := range roots {
		retained[index] = root + fmt.Sprintf(".netgo-before-restore-%d", time.Now().UnixNano())
		if err := os.Rename(root, retained[index]); err != nil {
			return rollback(err, index)
		}
		if err := os.Rename(next[index], root); err != nil {
			recovery := os.Rename(retained[index], root)
			return rollback(errors.Join(err, recovery), index)
		}
	}
	// Private recovery copies remain explicit until the operator removes them.
	return nil
}
func (m Manager) restorePermissions(index int, root string) error {
	return filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		uid, gid := 991, 991
		mode := os.FileMode(0600)
		if d.IsDir() {
			mode = 0700
		}
		if index == 3 {
			uid, gid = 0, 0
		}
		if index == 0 {
			uid = 0
			if d.IsDir() {
				mode = 0750
			} else {
				rel, _ := filepath.Rel(root, path)
				mode = configMode(filepath.ToSlash(rel))
				if rel == "setup.json" || rel == "forwarding.json" || rel == "bypass-network.json" {
					mode = 0600
				}
			}
		}
		if err = os.Chmod(path, mode); err != nil {
			return err
		}
		if m.Root != "" {
			return nil
		}
		return os.Chown(path, uid, gid)
	})
}

func copyTree(source, target string) error {
	return filepath.WalkDir(source, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.Type()&os.ModeSymlink != 0 {
			return errors.New("restore symlink forbidden")
		}
		rel, err := filepath.Rel(source, path)
		if err != nil {
			return err
		}
		dst := filepath.Join(target, rel)
		if d.IsDir() {
			return os.MkdirAll(dst, 0700)
		}
		input, err := os.Open(path)
		if err != nil {
			return err
		}
		defer input.Close()
		return securefile.CreateFrom(dst, input, 0600)
	})
}
