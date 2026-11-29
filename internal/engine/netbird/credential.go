package netbird

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"netgo/internal/securefile"
	"os"
	"strings"
	"sync"
	"time"
)

// Credential is replaced as a single protected document, so token and expiry
// cannot disagree after a crash. Only the server process rotates credentials.
type Credential struct {
	Token       string    `json:"token"`
	UserID      string    `json:"user_id"`
	TokenID     string    `json:"token_id"`
	ExpiresAt   time.Time `json:"expires_at"`
	PreviousID  string    `json:"previous_id,omitempty"`
	PendingName string    `json:"pending_name,omitempty"`
}
type CredentialFile struct {
	Path string
	mu   sync.Mutex
}

func ReadCredential(path string) (Credential, error) {
	var c Credential
	info, err := os.Lstat(path)
	if err != nil {
		return c, err
	}
	if !info.Mode().IsRegular() || info.Size() > 8192 || info.Mode().Perm()&0077 != 0 && os.PathSeparator != '\\' {
		return c, errors.New("management credential must be a protected regular file")
	}
	b, err := os.ReadFile(path)
	if err != nil {
		return c, err
	}
	defer clear(b)
	if err = json.Unmarshal(b, &c); err != nil {
		return c, errors.New("invalid management credential document")
	}
	if c.UserID == "" || strings.TrimSpace(c.Token) == "" || c.ExpiresAt.IsZero() {
		return c, errors.New("incomplete management credential")
	}
	return c, nil
}
func WriteCredential(path string, c Credential) error {
	b, err := json.Marshal(c)
	if err != nil {
		return err
	}
	defer clear(b)
	return securefile.Write(path, b, 0600)
}
func NewManagement(endpoint, path string, client *http.Client) (*Management, error) {
	if _, err := ReadCredential(path); err != nil {
		return nil, err
	}
	return &Management{URL: endpoint, Credentials: &CredentialFile{Path: path}, Client: client}, nil
}

// CheckUserDeletion prevents irreversible local revocation of the upstream owner
// or the active management identity. A failed preflight leaves local state intact.
func (m *Management) CheckUserDeletion(ctx context.Context, id string) error {
	if m.Credentials != nil {
		c, err := ReadCredential(m.Credentials.Path)
		if err != nil {
			return err
		}
		if c.UserID == id {
			return errors.New("protected_management_identity")
		}
	}
	return nil
}

// MaintainCredential validates and durably commits the replacement before
// revoking the previous token. A failed revocation remains in the document.
func (m *Management) MaintainCredential(ctx context.Context, now time.Time) error {
	if m.Credentials == nil {
		return nil
	}
	f := m.Credentials
	f.mu.Lock()
	defer f.mu.Unlock()
	c, err := ReadCredential(f.Path)
	if err != nil {
		return err
	}
	base := "/users/" + url.PathEscape(c.UserID) + "/tokens"
	// Recover a lost create response without leaking one new token per retry.
	// A pending name is persisted before POST and belongs only to this rotation.
	if c.TokenID == "" || c.PendingName != "" {
		var tokens []struct {
			ID        string    `json:"id"`
			Name      string    `json:"name"`
			ExpiresAt time.Time `json:"expiration_date"`
		}
		if _, err = m.Request(ctx, "GET", base, nil, &tokens); err != nil {
			return err
		}
		for _, token := range tokens {
			if c.TokenID == "" && token.Name == "setup-token" {
				c.TokenID = token.ID
				c.ExpiresAt = token.ExpiresAt
			}
			if c.PendingName != "" && token.Name == c.PendingName && token.ID != c.TokenID {
				if _, err = m.Request(ctx, "DELETE", base+"/"+url.PathEscape(token.ID), nil, nil); err != nil {
					return err
				}
			}
		}
		if c.TokenID == "" {
			return errors.New("initial management token identity missing")
		}
		c.PendingName = ""
		if err = WriteCredential(f.Path, c); err != nil {
			return err
		}
	}
	cleanup := func() error {
		if c.PreviousID == "" {
			return nil
		}
		_, err := m.Request(ctx, "DELETE", base+"/"+url.PathEscape(c.PreviousID), nil, nil)
		var status *HTTPError
		if errors.As(err, &status) && status.Status == http.StatusNotFound {
			err = nil
		}
		if err != nil {
			return err
		}
		c.PreviousID = ""
		return WriteCredential(f.Path, c)
	}
	if err = cleanup(); err != nil {
		return err
	}
	if now.Before(c.ExpiresAt.Add(-14 * 24 * time.Hour)) {
		return nil
	}
	if !now.Before(c.ExpiresAt) {
		return errors.New("management credential expired; replace it using credential maintenance")
	}
	var generated struct {
		PlainToken string `json:"plain_token"`
		PAT        struct {
			ID        string    `json:"id"`
			ExpiresAt time.Time `json:"expiration_date"`
		} `json:"personal_access_token"`
	}
	c.PendingName = "netgo-management-" + now.UTC().Format("20060102T150405.000000000")
	if err = WriteCredential(f.Path, c); err != nil {
		return err
	}
	_, err = m.Request(ctx, "POST", base, map[string]any{"name": c.PendingName, "expires_in": 90}, &generated)
	if err != nil {
		return err
	}
	if generated.PlainToken == "" || generated.PAT.ID == "" || !generated.PAT.ExpiresAt.After(now.Add(24*time.Hour)) {
		return errors.New("invalid management credential response")
	}
	fresh := &Management{URL: m.URL, Token: generated.PlainToken, Client: m.Client}
	if _, err = fresh.Request(ctx, "GET", base+"/"+url.PathEscape(generated.PAT.ID), nil, nil); err != nil {
		return err
	}
	next := Credential{Token: generated.PlainToken, UserID: c.UserID, TokenID: generated.PAT.ID, ExpiresAt: generated.PAT.ExpiresAt, PreviousID: c.TokenID}
	if err = WriteCredential(f.Path, next); err != nil {
		// A directory sync error can happen after rename. Keep both tokens valid;
		// the durable creation intent or previous_id resolves the next attempt.
		return err
	}
	c = next
	return cleanup()
}
