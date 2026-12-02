package api

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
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
		if section == "sessions" {
			path = "/netgo/v2/admin/sessions"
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
		if section == "sessions" && (len(page) != 2 || string(page["sessions"]) != "[]") {
			t.Fatal("unexpected session response", page)
		}
	}
}
