package node

import (
	"os"
	"testing"
)

func TestContainerRuntimeDirectoriesIncludeDDNSInput(t *testing.T) {
	m := Manager{Root: t.TempDir()}
	if err := m.containerRuntimeDirectories(); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{"/run/netgo-router", "/run/netgo-helper", "/run/netgo-ddns"} {
		info, err := os.Stat(m.path(path))
		if err != nil || !info.IsDir() {
			t.Fatalf("missing runtime directory %s: %v", path, err)
		}
	}
}
