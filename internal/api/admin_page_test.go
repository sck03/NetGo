package api

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"netgo/internal/model"
	"netgo/internal/store"
	"testing"
)

func TestAdminListsDoNotCollectDiagnostics(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	s := Server{Store: db}
	mux := http.NewServeMux()
	s.adminRoutes(func(pattern string, _ bool, handler http.HandlerFunc) { mux.HandleFunc(pattern, handler) })
	for _, section := range []string{"users", "resources", "devices", "sessions"} {
		w := httptest.NewRecorder()
		path := "/netgo/v2/admin/state?section=" + section
		if section == "sessions" || section == "devices" {
			path = "/netgo/v2/admin/" + section
		}
		mux.ServeHTTP(w, httptest.NewRequest("GET", path, nil))
		var page map[string]json.RawMessage
		if err := json.Unmarshal(w.Body.Bytes(), &page); err != nil || w.Code != 200 {
			t.Fatal(w.Code, w.Body.String(), err)
		}
		for _, field := range []string{"runtime", "revision", "observed_revision", "last_error"} {
			if _, exists := page[field]; exists {
				t.Fatalf("%s unnecessarily includes %s", section, field)
			}
		}
		if _, exists := page["network"]; exists != (section == "resources") {
			t.Fatal("network metadata returned on wrong page", section)
		}
		if (section == "sessions" || section == "devices") && (len(page) != 2 || string(page[section]) != "[]") {
			t.Fatal("unexpected list response", page)
		}
	}
	w := httptest.NewRecorder()
	mux.ServeHTTP(w, httptest.NewRequest("GET", "/netgo/v2/admin/state?section=devices", nil))
	if w.Code != http.StatusBadRequest {
		t.Fatal("unexpected legacy device section", w.Code)
	}
}

func TestDevicePageContainsOnlyDisplayFields(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	err = db.Update(func(st *model.State) error {
		st.Users["u"] = model.User{ID: "u", Alias: "alice", Email: "owner@example.invalid"}
		st.Devices["d"] = model.Device{ID: "d", UserID: "u", PublicKey: "device-key", PeerID: "peer", WireGuardKey: "wg", DeletePending: true, CleanupRetry: model.CleanupRetry{CleanupAttempts: 2}}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	s := Server{Store: db}
	mux := http.NewServeMux()
	s.adminRoutes(func(pattern string, adminOnly bool, handler http.HandlerFunc) {
		if pattern == "GET /netgo/v2/admin/devices" && !adminOnly {
			t.Fatal("missing administrator check")
		}
		mux.HandleFunc(pattern, handler)
	})
	w := httptest.NewRecorder()
	mux.ServeHTTP(w, httptest.NewRequest("GET", "/netgo/v2/admin/devices", nil))
	var page struct {
		Devices []map[string]any `json:"devices"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &page); err != nil || w.Code != 200 || len(page.Devices) != 1 {
		t.Fatal(w.Body.String(), err)
	}
	row := page.Devices[0]
	if row["owner"] != "alice" || row["delete_pending"] != true || row["cleanup_attempts"] != float64(2) {
		t.Fatal(row)
	}
	for key := range row {
		switch key {
		case "id", "owner", "ip", "created_at", "delete_pending", "cleanup_blocked", "cleanup_after", "cleanup_attempts":
		default:
			t.Errorf("unexpected device field %q", key)
		}
	}
}
