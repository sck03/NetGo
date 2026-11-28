package api

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"netgo/internal/model"
	"netgo/internal/remote"
	"netgo/internal/store"
	"strings"
	"testing"
	"time"
)

func TestGrantMutationReturnsTheSameSummaryAsList(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	now := time.Now()
	c := model.Credential{TokenHash: model.Hash("admin"), UserID: "u", DeviceID: "d", ExpiresAt: now.Add(time.Hour)}
	if err = db.Update(func(st *model.State) error {
		st.Users["u"] = model.User{ID: "u", Role: "admin"}
		st.Devices["d"] = model.Device{ID: "d", UserID: "u"}
		st.Devices["h"] = model.Device{ID: "h", UserID: "u"}
		st.Credentials[c.TokenHash] = c
		st.Hosts["h"] = model.Host{ID: "h", Capabilities: 1, Revision: 1}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	s := Server{Store: db, Remote: &remote.Manager{Store: db, Now: func() time.Time { return now }}}
	mux := http.NewServeMux()
	s.remoteRoutes(func(pattern string, _ bool, handler http.HandlerFunc) { mux.HandleFunc(pattern, handler) })
	call := func(method, path, body string) *httptest.ResponseRecorder {
		req := httptest.NewRequest(method, path, strings.NewReader(body))
		req = req.WithContext(context.WithValue(req.Context(), credKey, c))
		w := httptest.NewRecorder()
		mux.ServeHTTP(w, req)
		if w.Code != 200 {
			t.Fatalf("%s: %d %s", method, w.Code, w.Body.String())
		}
		return w
	}
	var saved remote.GrantSummary
	w := call("PUT", "/netgo/v2/admin/remote/grants", `{"user_id":"u","host_id":"h","capabilities":1}`)
	if err = json.Unmarshal(w.Body.Bytes(), &saved); err != nil {
		t.Fatal(err)
	}
	if !saved.Active || saved.EditToken == "" {
		t.Fatal("mutation omitted authoritative grant summary", w.Body.String())
	}
	var page remote.GrantPage
	w = call("GET", "/netgo/v2/admin/remote/grants?host_id=h", "")
	if err = json.Unmarshal(w.Body.Bytes(), &page); err != nil {
		t.Fatal(err)
	}
	if len(page.Grants) != 1 || page.Grants[0] != saved {
		t.Fatal("mutation and list contracts disagree", page)
	}
}
