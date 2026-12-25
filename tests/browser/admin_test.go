//go:build browser

// Build the production UI before running go test -count=1 -tags browser ./tests/browser.
package browser_test

import (
	"context"
	"fmt"
	"net/http/httptest"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"netgo/internal/api"
	"netgo/internal/identity"
	"netgo/internal/model"
	"netgo/internal/remote"
	"netgo/internal/session"
	"netgo/internal/site"
	"netgo/internal/store"
	"netgo/internal/webui"
)

// Replace only the external identity provider. Browser login goes through the real API.
type provider struct{}

func (provider) UserActive(_ context.Context, id string) error {
	if id != "u000" {
		return model.ErrUnauthorized
	}
	return nil
}

func (provider) Authorize(_ context.Context, email, password, nonce, _ string) (string, error) {
	if email != "u000@example.test" || password != "fixture" {
		return "", model.ErrUnauthorized
	}
	return nonce, nil
}

func (provider) Exchange(_ context.Context, code, _ string) (identity.Tokens, error) {
	return identity.Tokens{Subject: "u000", Nonce: code, IDToken: "test", Expiry: time.Now().Add(time.Hour)}, nil
}

func seed(st *model.State) error {
	now := time.Now().UTC()
	for i := range 51 {
		id := fmt.Sprintf("u%03d", i)
		u := model.User{ID: id, Alias: id, Name: "Demo " + id, Email: id + "@example.test",
			MaxDevices: 2, MaxSessions: 1, MaxRemoteSessions: 1, Role: "user"}
		switch i {
		case 0:
			u.Role = "admin"
		case 1:
			u.Name = strings.Repeat("W", 60)
			u.Email = strings.Repeat("a", 63) + "@example.test"
		}
		st.Users[id] = u
		device := "device" + id
		if i == 1 {
			device = strings.Repeat("d", 64)
		}
		ip := fmt.Sprintf("10.0.0.%d", i+1)
		st.Devices[device] = model.Device{ID: device, UserID: id, IP: ip, CreatedAt: now}
		st.Leases[id] = model.Lease{ID: id, UserID: id, DeviceID: device, IP: ip, ExpiresAt: now.Add(time.Hour)}
	}
	st.Hosts["deviceu002"] = model.Host{ID: "deviceu002", Name: "Office", Enabled: true, Capabilities: 3, Revision: 1, LastSeen: now}
	st.Resources["test"] = model.Resource{ID: "test", Name: strings.Repeat("resource", 8), CIDR: "192.168.1.1/32",
		Protocol: "tcp", Ports: []uint16{80}, Enabled: true}
	for range 100 {
		st.Record("", "fixture.old", "test")
	}
	st.Record(strings.Repeat("a", 64), "admin.account.cleanup.long_action", strings.Repeat("b", 64))
	st.RemoteSessions["history"] = model.RemoteSession{ID: "history", UserID: "u001",
		ControllerID: strings.Repeat("c", 64), HostID: strings.Repeat("h", 64), Capabilities: 1,
		CreatedAt: now.Add(-30 * time.Minute), ActivatedAt: now.Add(-15 * time.Minute),
		ClosedAt: now.Add(-time.Minute), State: "closed", CloseReason: "host_closed"}
	return nil
}

func TestAdminConsole(t *testing.T) {
	db, err := store.Open(filepath.Join(t.TempDir(), "ui.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if err := db.Update(seed); err != nil {
		t.Fatal(err)
	}
	srv := httptest.NewUnstartedServer(nil)
	defer srv.Close()
	s := api.Server{
		Store: db, Web: webui.Handler(), Sessions: &session.Manager{Store: db},
		Remote: &remote.Manager{Store: db, SiteID: "lab"},
		Auth:   &identity.Native{Store: db, SiteID: "lab", Provider: provider{}},
		Config: site.Config{Site: site.Profile{ID: "lab", Origin: "https://" + srv.Listener.Addr().String(), Name: "UI test", Protocol: 2}},
	}
	srv.Config.Handler = s.Handler()
	srv.StartTLS()
	widths := []string{"320", "360", "390", "480", "481", "700", "701", "768", "1024", "1366"}
	args := append([]string{"-B", "-X", "utf8", "admin.py", srv.URL}, widths...)
	out, err := exec.CommandContext(t.Context(), "python", args...).CombinedOutput()
	t.Logf("%s", out)
	if err != nil {
		t.Fatal(err)
	}
	st, err := db.View()
	if err != nil {
		t.Fatal(err)
	}
	page, err := db.Audit(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	updates := 0
	for _, e := range page.Events {
		if e.Action == "user.update" {
			updates++
		}
	}
	u := st.Users["u050"]
	if int(u.EditRevision) != len(widths) || updates != len(widths) || u.AuthRevision != 0 {
		t.Fatalf("edit revision %d, update audits %d, auth revision %d", u.EditRevision, updates, u.AuthRevision)
	}
}
