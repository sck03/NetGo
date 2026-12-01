package node

import (
	"archive/zip"
	"bufio"
	"errors"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

func stagePackage(path, expected string) (root string, cleanup func(), result error) {
	if !regexp.MustCompile(`^[0-9a-fA-F]{64}$`).MatchString(expected) {
		return "", nil, errors.New("需要可信 SHA256 摘要")
	}
	actual, err := sha(path)
	if err != nil || !strings.EqualFold(actual, expected) {
		return "", nil, errors.New("安装包 SHA256 校验失败")
	}
	z, err := zip.OpenReader(path)
	if err != nil {
		return "", nil, err
	}
	defer z.Close()
	if len(z.File) > 1000 {
		return "", nil, errors.New("安装包文件过多")
	}
	total := uint64(0)
	seen := map[string]bool{}
	for _, e := range z.File {
		total += e.UncompressedSize64
		name := e.Name
		if total > 1<<30 || filepath.IsAbs(name) || strings.ContainsAny(name, "\\:") || filepath.ToSlash(filepath.Clean(name)) != name || name == ".." || strings.HasPrefix(name, "../") || seen[name] || e.FileInfo().Mode()&os.ModeSymlink != 0 {
			return "", nil, errors.New("安装包含非法路径、重复或过大文件")
		}
		seen[name] = true
	}
	root, err = os.MkdirTemp("", "netgo-node-package-")
	if err != nil {
		return "", nil, err
	}
	cleanup = func() { _ = os.RemoveAll(root) }
	defer func() {
		if result != nil {
			cleanup()
		}
	}()
	for _, e := range z.File {
		target := filepath.Join(root, e.Name)
		if e.FileInfo().IsDir() {
			if err = os.MkdirAll(target, 0750); err != nil {
				return root, cleanup, err
			}
			continue
		}
		if err = os.MkdirAll(filepath.Dir(target), 0750); err != nil {
			return root, cleanup, err
		}
		stream, e2 := e.Open()
		if e2 != nil {
			return root, cleanup, e2
		}
		mode := os.FileMode(0644)
		if e.FileInfo().Mode()&0111 != 0 {
			mode = 0755
		}
		file, e2 := os.OpenFile(target, os.O_CREATE|os.O_EXCL|os.O_WRONLY, mode)
		if e2 != nil {
			stream.Close()
			return root, cleanup, e2
		}
		_, e2 = io.Copy(file, stream)
		stream.Close()
		file.Close()
		if e2 != nil {
			return root, cleanup, e2
		}
	}
	if err = verifyPackage(root); err != nil {
		return root, cleanup, err
	}
	return root, cleanup, nil
}
func verifyPackage(root string) error {
	path := filepath.Join(root, "SHA256SUMS")
	file, err := os.Open(path)
	if err != nil {
		return err
	}
	defer file.Close()
	scanner := bufio.NewScanner(file)
	listed := map[string]bool{}
	for scanner.Scan() {
		parts := strings.Split(scanner.Text(), "  ")
		if len(parts) != 2 || !regexp.MustCompile(`^[0-9a-f]{64}$`).MatchString(parts[0]) || parts[1] == "SHA256SUMS" || filepath.IsAbs(parts[1]) || strings.ContainsAny(parts[1], "\\:") || filepath.ToSlash(filepath.Clean(parts[1])) != parts[1] || strings.HasPrefix(parts[1], "../") || listed[parts[1]] {
			return errors.New("非法安装包摘要清单")
		}
		listed[parts[1]] = true
		actual, e := sha(filepath.Join(root, parts[1]))
		if e != nil || actual != parts[0] {
			return errors.New("安装包文件摘要不匹配")
		}
	}
	if err = scanner.Err(); err != nil {
		return err
	}
	return filepath.WalkDir(root, func(path string, entry os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return nil
		}
		name, _ := filepath.Rel(root, path)
		name = filepath.ToSlash(name)
		if name != "SHA256SUMS" && !listed[name] {
			return errors.New("安装包有未列出的文件")
		}
		return nil
	})
}
