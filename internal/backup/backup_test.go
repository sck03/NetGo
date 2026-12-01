package backup

import (
	"archive/zip"
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestEncryptedRoundtripTamperAndWrongPassword(t *testing.T) {
	pass := []byte("a-long-test-password")
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "config"), []byte("sensitive configuration"), 0600); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "snapshot.netgo")
	if err := Create(path, []string{root}, pass); err != nil {
		t.Fatal(err)
	}
	plain, e := Read(path, pass)
	if e != nil {
		t.Fatal(e)
	}
	restored := filepath.Join(t.TempDir(), "restored")
	if e = Restore(plain, restored); e != nil {
		t.Fatal(e)
	}
	config, e := os.ReadFile(filepath.Join(restored, "root-000", "config"))
	if e != nil || string(config) != "sensitive configuration" {
		t.Fatalf("snapshot content: %q, %v", config, e)
	}
	if _, e = Read(path, []byte("wrong password")); e == nil {
		t.Fatal("wrong password accepted")
	}
	b, e := os.ReadFile(path)
	if e != nil {
		t.Fatal(e)
	}
	b[len(b)-1] ^= 1
	if e = os.WriteFile(path, b, 0600); e != nil {
		t.Fatal(e)
	}
	if _, e = Read(path, pass); e == nil {
		t.Fatal("tampering accepted")
	}
}
func TestSameBasenameRootsAreDistinctAndMapped(t *testing.T) {
	directory := t.TempDir()
	roots := []string{filepath.Join(directory, "etc", "netgo"), filepath.Join(directory, "var", "lib", "netgo")}
	for i, root := range roots {
		if err := os.MkdirAll(root, 0700); err != nil {
			t.Fatal(err)
		}
		_ = os.WriteFile(filepath.Join(root, "data"), []byte{byte(i)}, 0600)
	}
	archive, err := Archive(roots)
	if err != nil {
		t.Fatal("default production roots could not be backed up", err)
	}
	dest := filepath.Join(t.TempDir(), "restore")
	if err = Restore(archive, dest); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(filepath.Join(dest, "manifest.json"))
	if err != nil {
		t.Fatal(err)
	}
	var manifest struct {
		Roots map[string]string `json:"archive_root_map"`
	}
	if err = json.Unmarshal(b, &manifest); err != nil {
		t.Fatal(err)
	}
	if len(manifest.Roots) != 2 {
		t.Fatal(manifest)
	}
	for name, source := range manifest.Roots {
		b, err := os.ReadFile(filepath.Join(dest, name, "data"))
		if err != nil {
			t.Fatal(err)
		}
		expected, err := os.ReadFile(filepath.Join(source, "data"))
		if err != nil || !bytes.Equal(b, expected) {
			t.Fatal("backup roots collided", source, b, expected)
		}
	}
}
func TestRestoreRejectsTraversalBeforeWriting(t *testing.T) {
	var b bytes.Buffer
	z := zip.NewWriter(&b)
	f, _ := z.Create("../escape")
	f.Write([]byte("bad"))
	z.Close()
	dest := filepath.Join(t.TempDir(), "restore")
	if e := Restore(b.Bytes(), dest); e == nil {
		t.Fatal("path traversal accepted")
	}
	if _, e := os.Stat(dest); !os.IsNotExist(e) {
		t.Fatal("unsafe restore created output")
	}
}
func TestBackupRestoreIsolatedDirectory(t *testing.T) {
	root := t.TempDir()
	os.WriteFile(filepath.Join(root, "data.json"), []byte("{}"), 0600)
	b, e := Archive([]string{root})
	if e != nil {
		t.Fatal(e)
	}
	dest := filepath.Join(t.TempDir(), "restored")
	if e = Restore(b, dest); e != nil {
		t.Fatal(e)
	}
	if e = Restore(b, dest); e == nil {
		t.Fatal("existing destination overwritten")
	}
}

func TestSnapshotPreservesEmptyRootsAndDirectories(t *testing.T) {
	base := t.TempDir()
	roots := []string{filepath.Join(base, "empty"), filepath.Join(base, "tree")}
	for _, path := range []string{roots[0], filepath.Join(roots[1], "nested", "empty")} {
		if err := os.MkdirAll(path, 0700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(roots[1], "data"), []byte("current"), 0600); err != nil {
		t.Fatal(err)
	}
	snapshot := filepath.Join(base, "snapshot.enc")
	password := []byte("test-private-password")
	if err := Create(snapshot, roots, password); err != nil {
		t.Fatal(err)
	}
	if err := Create(snapshot, roots, password); err == nil {
		t.Fatal("existing snapshot overwritten")
	}
	plain, err := Read(snapshot, password)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(plain)
	dest := filepath.Join(base, "restore")
	if err = Restore(plain, dest); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{"root-000", "root-001/nested/empty"} {
		info, err := os.Stat(filepath.Join(dest, path))
		if err != nil || !info.IsDir() {
			t.Fatal("empty directory lost", path, err)
		}
	}
	if _, err = Read(snapshot, []byte("wrong-password")); err == nil {
		t.Fatal("wrong password accepted")
	}
}
