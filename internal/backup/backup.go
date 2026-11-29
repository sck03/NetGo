package backup

import (
	"archive/zip"
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"golang.org/x/crypto/scrypt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

const MaxBytes int64 = 256 << 20
const MaxEntries = 100000
const MaxArchiveBytes = MaxBytes + (16 << 20)

var magic = []byte("NETGO-BACKUP-1\n")

func aead(password, salt []byte) (cipher.AEAD, error) {
	key, err := scrypt.Key(password, salt, 32768, 8, 1, 32)
	if err != nil {
		return nil, err
	}
	defer clear(key)
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

// seal consumes plain. The small authenticated header is written separately so
// snapshot creation can reuse the archive buffer instead of duplicating it.
func seal(plain, password []byte) ([]byte, []byte, error) {
	if len(password) < 12 {
		return nil, nil, errors.New("backup password must contain at least 12 bytes")
	}
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return nil, nil, err
	}
	g, err := aead(password, salt)
	if err != nil {
		return nil, nil, err
	}
	nonce := make([]byte, g.NonceSize())
	if _, err = rand.Read(nonce); err != nil {
		return nil, nil, err
	}
	header := append(append(append([]byte{}, magic...), salt...), nonce...)
	return header, g.Seal(plain[:0], nonce, plain, header), nil
}
func Encrypt(plain, password []byte) ([]byte, error) {
	copy := append([]byte{}, plain...)
	defer clear(copy)
	header, body, err := seal(copy, password)
	if err != nil {
		return nil, err
	}
	defer clear(body)
	return append(header, body...), nil
}
func decrypt(data, password []byte, consume bool) ([]byte, error) {
	if len(data) < len(magic)+16+12+16 || !bytes.HasPrefix(data, magic) {
		return nil, errors.New("invalid backup")
	}
	off := len(magic)
	g, err := aead(password, data[off:off+16])
	if err != nil {
		return nil, err
	}
	n := off + 16 + g.NonceSize()
	var dst []byte
	if consume {
		dst = data[n:n]
	}
	out, err := g.Open(dst, data[off+16:n], data[n:], data[:n])
	if err != nil {
		return nil, errors.New("wrong password or damaged backup")
	}
	return out, nil
}
func Decrypt(data, password []byte) ([]byte, error) { return decrypt(data, password, false) }
func Archive(roots []string) ([]byte, error) {
	var b bytes.Buffer
	w := zip.NewWriter(&b)
	seen := map[string]bool{}
	rootMap := map[string]string{}
	total := int64(0)
	entries := 0
	for index, root := range roots {
		root, e := filepath.Abs(root)
		if e != nil {
			return nil, e
		}
		if seen[root] || root == filepath.VolumeName(root)+string(os.PathSeparator) {
			return nil, errors.New("duplicate or filesystem-wide backup root")
		}
		seen[root] = true
		base := fmt.Sprintf("root-%03d", index)
		rootMap[base] = root
		e = filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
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
			rel, e := filepath.Rel(root, path)
			if e != nil {
				return e
			}
			name := filepath.ToSlash(filepath.Join(base, rel))
			if d.IsDir() {
				_, e = w.Create(name + "/")
				return e
			}
			info, e := d.Info()
			if e != nil {
				return e
			}
			if !info.Mode().IsRegular() {
				return errors.New("backup contains nonregular file")
			}
			total += info.Size()
			if total > MaxBytes {
				return errors.New("backup exceeds 256 MB; use documented external consistent snapshot")
			}
			f, e := w.Create(name)
			if e != nil {
				return e
			}
			input, e := os.Open(path)
			if e != nil {
				return e
			}
			defer input.Close()
			copied, err := io.Copy(f, io.LimitReader(input, info.Size()+1))
			if err != nil {
				return err
			}
			if copied != info.Size() {
				return errors.New("backup file changed during consistent snapshot")
			}
			return e
		})
		if e != nil {
			return nil, e
		}
	}
	manifest, err := w.Create("manifest.json")
	if err != nil {
		return nil, err
	}
	if err = json.NewEncoder(manifest).Encode(map[string]any{"format": 2, "roots": roots, "archive_root_map": rootMap, "requires_stopped_services": true}); err != nil {
		return nil, err
	}
	if e := w.Close(); e != nil {
		return nil, e
	}
	if int64(b.Len()) > MaxArchiveBytes {
		return nil, errors.New("backup metadata exceeds archive limit")
	}
	return b.Bytes(), nil
}
func Restore(plain []byte, dest string) error {
	abs, e := filepath.Abs(dest)
	if e != nil {
		return e
	}
	if _, e = os.Lstat(abs); !os.IsNotExist(e) {
		return errors.New("restore target must not exist")
	}
	r, e := zip.NewReader(bytes.NewReader(plain), int64(len(plain)))
	if e != nil {
		return e
	}
	if len(r.File) > MaxEntries+1 {
		return errors.New("archive has too many entries")
	}
	total := uint64(0)
	names := map[string]bool{}
	for _, f := range r.File {
		clean := filepath.Clean(filepath.FromSlash(f.Name))
		if filepath.IsAbs(clean) || clean == ".." || strings.HasPrefix(clean, ".."+string(os.PathSeparator)) || strings.ContainsAny(clean, ":\x00") || f.Mode()&os.ModeSymlink != 0 || names[clean] {
			return errors.New("unsafe archive path")
		}
		names[clean] = true
		if f.UncompressedSize64 > uint64(MaxArchiveBytes)-total {
			return errors.New("archive expansion exceeds limit")
		}
		total += f.UncompressedSize64
	}
	if e = os.Mkdir(abs, 0700); e != nil {
		return e
	}
	for _, f := range r.File {
		path := filepath.Join(abs, filepath.FromSlash(f.Name))
		if e = os.MkdirAll(filepath.Dir(path), 0700); e != nil {
			return e
		}
		if f.FileInfo().IsDir() {
			if e = os.MkdirAll(path, 0700); e != nil {
				return e
			}
			continue
		}
		in, e := f.Open()
		if e != nil {
			return e
		}
		out, e := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
		if e != nil {
			in.Close()
			return e
		}
		_, e = io.Copy(out, io.LimitReader(in, 256<<20))
		in.Close()
		ce := out.Close()
		if e != nil {
			return e
		}
		if ce != nil {
			return ce
		}
	}
	return nil
}
