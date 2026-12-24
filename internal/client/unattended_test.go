package client

import (
	"encoding/json"
	"errors"
	"net/http/httptest"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"testing"
	"time"
)

type loginVault map[string][]byte

type blockedLoginVault struct {
	loginVault
	started, resume chan struct{}
}

func (v blockedLoginVault) Write(id string, b []byte) error {
	if string(b) != "{}" {
		close(v.started)
		<-v.resume
	}
	return v.loginVault.Write(id, b)
}

func TestSlowLoginSaveAllowsStatusAndCannotOvertakeDisable(t *testing.T) {
	v := blockedLoginVault{loginVault{}, make(chan struct{}), make(chan struct{})}
	c := &Controller{Root: t.TempDir(), Vault: v, remember: true}
	saved, disabled := make(chan error, 1), make(chan error, 1)
	go func() { saved <- c.saveVerifiedLogin(0, site.Profile{ID: "site"}, "user", "test", false) }()
	select {
	case <-v.started:
	case <-time.After(2 * time.Second):
		close(v.resume)
		t.Fatal("save did not start")
	}
	go func() { disabled <- c.DisableUnattended() }()
	read := make(chan Status, 1)
	go func() { read <- c.Status() }()
	select {
	case <-read:
	case <-time.After(time.Second):
		t.Error("status blocked by vault I/O")
	}
	close(v.resume)
	if err := <-saved; err != nil {
		t.Error(err)
	}
	if err := <-disabled; err != nil {
		t.Error(err)
	}
	if c.UnattendedSite() != "" || string(v.loginVault[unattendedKey("site")]) != "{}" {
		t.Fatal("stale verified login survived disable")
	}
}

func (v loginVault) Read(id string) ([]byte, error) {
	b, ok := v[id]
	if !ok {
		return nil, os.ErrNotExist
	}
	return append([]byte(nil), b...), nil
}
func (v loginVault) Write(id string, b []byte) error { v[id] = append([]byte(nil), b...); return nil }
func TestUnattendedRequiresCurrentOptIn(t *testing.T) {
	v := loginVault{}
	c := &Controller{Root: t.TempDir(), Vault: v, status: Status{Generation: 3}}
	p := site.Profile{ID: "site", Origin: "https://site.example", CA: "trust", Protocol: 2}
	if e := c.saveVerifiedLogin(3, p, "user", "secret", false); e != nil || c.UnattendedSite() != "" {
		t.Fatal("saved without opt-in", e)
	}
	c.remember = true
	if e := c.saveVerifiedLogin(2, p, "user", "secret", false); e != nil || c.UnattendedSite() != "" {
		t.Fatal("stale login saved", e)
	}
	if e := c.saveVerifiedLogin(3, p, "user", "secret", true); e != nil || c.UnattendedSite() != "site" {
		t.Fatal("opt-in lost", e)
	}
	var saved unattendedLogin
	if e := json.Unmarshal(v[unattendedKey("site")], &saved); e != nil || saved.Password != "secret" || !saved.Internet {
		t.Fatal("vault record", e)
	}
	marker, _ := os.ReadFile(filepath.Join(c.Root, "unattended.json"))
	if string(marker) != "site" {
		t.Fatal("secret in settings")
	}
	if e := c.DisableUnattended(); e != nil {
		t.Fatal(e)
	}
	if c.UnattendedSite() != "" || c.remember || string(v[unattendedKey("site")]) != "{}" {
		t.Fatal("disabled credentials survived")
	}
	if e := c.RestoreUnattended("site"); e == nil || e.Error() != "unattended_disabled" {
		t.Fatal("restored disabled credentials", e)
	}
}
func TestUnattendedTrustAndVaultBinding(t *testing.T) {
	v := loginVault{}
	c := &Controller{Root: t.TempDir(), Vault: v, remember: true, status: Status{Generation: 1, State: "disconnected"}}
	p := site.Profile{ID: "site", Origin: "https://site.example", CA: "old", Protocol: 2}
	if e := c.saveVerifiedLogin(1, p, "user", "secret", false); e != nil {
		t.Fatal(e)
	}
	if e := c.RestoreUnattended(""); e == nil || e.Error() != "unattended_site_required" {
		t.Fatal("restored without an explicit site", e)
	}
	if e := c.RestoreUnattended("other"); e == nil || e.Error() != "unattended_site_mismatch" {
		t.Fatal("restored a different site", e)
	}
	if c.UnattendedSite() != "site" {
		t.Fatal("mismatched restore changed the saved site")
	}
	p.CA = "changed"
	b, _ := json.Marshal(p)
	if e := os.WriteFile(filepath.Join(c.Root, "site.json"), b, 0600); e != nil {
		t.Fatal(e)
	}
	if e := c.RestoreUnattended("site"); e == nil || e.Error() != "unattended_trust_changed" {
		t.Fatal("changed trust resumed", e)
	}
	v[unattendedKey("site")] = []byte("{}")
	if e := c.RestoreUnattended("site"); e == nil || e.Error() != "unattended_credentials_required" {
		t.Fatal("invalid vault record resumed", e)
	}
	delete(v, unattendedKey("site"))
	if e := c.RestoreUnattended("site"); !errors.Is(e, os.ErrNotExist) {
		t.Fatal(e)
	}
}

func TestUnattendedReplacesOnlyVerifiedSite(t *testing.T) {
	v := loginVault{}
	c := &Controller{Root: t.TempDir(), Vault: v, remember: true}
	save := func(id string) error { return c.saveVerifiedLogin(0, site.Profile{ID: id}, "user", "secret", false) }
	if save("first") != nil || save("second") != nil || c.UnattendedSite() != "second" || string(v[unattendedKey("first")]) != "{}" {
		t.Fatal("old site was not revoked")
	}
	c.remember = false
	if save("first") != nil || c.UnattendedSite() != "second" {
		t.Fatal("unrelated site changed grant")
	}
	if save("second") != nil || c.UnattendedSite() != "" || string(v[unattendedKey("second")]) != "{}" {
		t.Fatal("opt-out ignored")
	}
	c.remember = true
	if err := os.Mkdir(filepath.Join(c.Root, "unattended.json"), 0700); err != nil {
		t.Fatal(err)
	}
	if save("first") == nil || string(v[unattendedKey("first")]) != "{}" {
		t.Fatal("credential survived failed publication")
	}
}

func TestRestoreRequiresSingleSiteAndVerifiedAccount(t *testing.T) {
	c := &Controller{Root: t.TempDir(), Vault: loginVault{}, remember: true}
	p := site.Profile{ID: "site"}
	if err := c.saveVerifiedLogin(0, p, "first", "test", false); err != nil {
		t.Fatal(err)
	}
	if err := c.ConnectMode("missing", "second", "test", false, false); err == nil {
		t.Fatal("missing profile accepted")
	}
	h := c.Handler()
	for query, want := range map[string]string{
		"": "unattended_site_required", "?site=site&site=b": "unattended_site_required",
		"?site=other": "unattended_site_mismatch", "?site=site": "unattended_manual_login_required",
	} {
		w := httptest.NewRecorder()
		h.ServeHTTP(w, httptest.NewRequest("POST", "/desktop/unattended/restore"+query, nil))
		var body map[string]string
		if w.Code != 400 || json.Unmarshal(w.Body.Bytes(), &body) != nil || body["error"] != want {
			t.Fatalf("%q: %d %s", query, w.Code, w.Body)
		}
	}
	if err := c.saveVerifiedLogin(0, p, "stale", "test", false); err != nil || c.loginFloor == 0 {
		t.Fatal("stale login unblocked recovery", err)
	}
	c.status.Generation++
	if err := c.saveVerifiedLogin(1, p, "second", "test", false); err != nil || c.loginFloor != 0 {
		t.Fatal("verified login did not unblock recovery", err)
	}
}
