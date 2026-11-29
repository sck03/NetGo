package ipc

import (
	"os"
	"path/filepath"
	"strconv"
	"testing"
)

func TestHelperGroupListenerKeepsPrivateClientSocketRestrictions(t *testing.T) {
	if os.Geteuid() != 0 {
		t.Skip("helper listener requires Linux root")
	}
	dir := t.TempDir()
	if err := os.Chmod(dir, 0750); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "helper.sock")
	if listener, err := Listen(path, strconv.Itoa(os.Geteuid())); err == nil {
		listener.Close()
		t.Fatal("private client accepted group-readable directory")
	}
	listener, err := ListenGroup(path, os.Getegid())
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	info, err := os.Stat(path)
	if err != nil || info.Mode().Perm() != 0660 {
		t.Fatal(info, err)
	}
	if another, err := ListenGroup(path, os.Getegid()); err == nil {
		another.Close()
		t.Fatal("duplicate helper listener accepted")
	}
}
