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
	// t.TempDir embeds the full test name, exceeding sockaddr_un.sun_path
	// inside the project-local CI TMPDIR. Keep the directory private and short.
	dir, err := os.MkdirTemp("", "ipc-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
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
