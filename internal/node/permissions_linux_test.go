package node

import (
	"os"
	"path/filepath"
	"syscall"
	"testing"
)

func TestManagedDirectoriesIgnoreRestrictiveUmask(t *testing.T) {
	previous := syscall.Umask(0077)
	defer syscall.Umask(previous)
	for _, variant := range []struct{ role, runtime string }{{"server", ""}, {"server", "compose"}, {"vps", ""}} {
		t.Run(variant.role+"/"+variant.runtime, func(t *testing.T) {
			m := Manager{Role: variant.role, Root: physicalTemp(t)}
			if err := m.saveInstallation(Installation{Owner: Owner, Role: m.Role, Runtime: variant.runtime}); err != nil {
				t.Fatal(err)
			}
			private := filepath.Join(m.etc(), "rendered", "private.json")
			key := filepath.Join(m.etc(), "tls", "ca.key")
			for _, path := range []string{private, key} {
				if err := m.write(path, []byte("private"), 0600); err != nil {
					t.Fatal(err)
				}
			}
			certificate := filepath.Join(m.etc(), "tls", "control.crt")
			if err := m.write(certificate, []byte("certificate"), 0640); err != nil {
				t.Fatal(err)
			}
			data := m.path("/var/lib/" + filepath.Base(m.etc()))
			if err := m.dataDirectory(data, "netgo"); err != nil {
				t.Fatal(err)
			}
			for path, mode := range map[string]os.FileMode{
				m.base(): 0755, m.etc(): 0750, filepath.Dir(certificate): 0750,
				data: 0750, certificate: 0640, private: 0600, key: 0600,
				filepath.Dir(private): 0700, filepath.Dir(m.etc()): 0700,
			} {
				info, err := os.Stat(path)
				if err != nil {
					t.Fatal(err)
				}
				if info.Mode().Perm() != mode {
					t.Errorf("%s: permissions %o, want %o", path, info.Mode().Perm(), mode)
				}
			}
		})
	}
}
