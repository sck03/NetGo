package backup

import (
	"bytes"
	"errors"
	"io"
	"netgo/internal/securefile"
	"os"
	"path/filepath"
)

// CheckRoots is a capacity/shape preflight before stopping services. Archive
// repeats these checks while writers are stopped; a preflight is not a snapshot.
func CheckRoots(roots []string) error {
	var total int64
	entries := 0
	seen := map[string]bool{}
	for _, root := range roots {
		root, err := filepath.Abs(root)
		if err != nil {
			return err
		}
		if seen[root] || root == filepath.VolumeName(root)+string(os.PathSeparator) {
			return errors.New("duplicate or filesystem-wide backup root")
		}
		seen[root] = true
		err = filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
			if err != nil {
				return err
			}
			entries++
			if entries > MaxEntries {
				return errors.New("backup has too many entries")
			}
			if d.Type()&os.ModeSymlink != 0 {
				return errors.New("backup symlinks are not allowed")
			}
			if d.IsDir() {
				return nil
			}
			info, err := d.Info()
			if err != nil {
				return err
			}
			if !info.Mode().IsRegular() {
				return errors.New("backup contains nonregular file")
			}
			total += info.Size()
			if total > MaxBytes {
				return errors.New("backup exceeds 256 MB; use documented external consistent snapshot")
			}
			return nil
		})
		if err != nil {
			return err
		}
	}
	return nil
}

// Create atomically publishes a private encrypted snapshot. No complete
// ciphertext copy is retained alongside the archive on the normal path.
func Create(path string, roots []string, password []byte) error {
	if len(password) < 12 {
		return errors.New("backup password must contain at least 12 bytes")
	}
	plain, err := Archive(roots)
	if err != nil {
		return err
	}
	defer clear(plain)
	header, body, err := seal(plain, password)
	if err != nil {
		return err
	}
	defer clear(body)
	return securefile.CreateFrom(path, io.MultiReader(bytes.NewReader(header), bytes.NewReader(body)), 0600)
}

// Read bounds untrusted input and decrypts in place. The caller owns and clears
// the returned plaintext; a failed authentication never exposes partial output.
func Read(path string, password []byte) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	const limit = MaxArchiveBytes + 128
	info, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > limit {
		return nil, errors.New("invalid backup size or file type")
	}
	data := make([]byte, int(info.Size()))
	if _, err = io.ReadFull(f, data); err != nil {
		clear(data)
		return nil, err
	}
	var extra [1]byte
	if n, err := f.Read(extra[:]); n != 0 || err != io.EOF {
		clear(data)
		return nil, errors.New("backup changed while reading")
	}
	plain, err := decrypt(data, password, true)
	if err != nil {
		clear(data)
	}
	return plain, err
}
