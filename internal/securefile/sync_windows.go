//go:build windows

package securefile

// Directory fsync is a POSIX durability guarantee used by the Linux server.
func syncDirectory(string) error { return nil }
