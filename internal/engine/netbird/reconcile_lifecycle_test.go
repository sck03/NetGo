package netbird

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"netgo/internal/model"
	"netgo/internal/site"
	"netgo/internal/store"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestReconcileAccountLifetimeAndPeerReadHealth(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	now := time.Now()
	future := now.Add(time.Hour)
	err = db.Update(func(st *model.State) error {
		for _, id := range []string{"exit", "lan"} {
			protocol := "tcp"
			if id == "exit" {
				protocol = "internet"
			}
			st.Resources[id] = model.Resource{ID: id, CIDR: "0.0.0.0/0", Protocol: protocol, Enabled: true}
		}
		for _, u := range []model.User{{ID: "expired", ExpiresAt: now}, {ID: "active", ExpiresAt: future}, {ID: "deleting", DeletePending: true}} {
			u.Resources = []string{"exit", "lan"}
			st.Users[u.ID] = u
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	var failPeers atomic.Bool
	var mu sync.Mutex
	writes := map[string]map[string]any{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path == "/api/peers" {
			if failPeers.Load() {
				http.Error(w, "private upstream diagnostics", 503)
				return
			}
			w.Write([]byte(`[{"id":"old","user_id":"expired"},{"id":"live","user_id":"active"},{"id":"pending","user_id":"deleting"}]`))
			return
		}
		if req.Method == "GET" {
			w.Write([]byte("[]"))
			return
		}
		var data map[string]any
		if err := json.NewDecoder(req.Body).Decode(&data); err != nil {
			t.Error(err)
			return
		}
		name, _ := data["name"].(string)
		mu.Lock()
		writes[name] = data
		mu.Unlock()
		json.NewEncoder(w).Encode(map[string]string{"id": name})
	}))
	defer server.Close()
	r := Reconciler{Store: db, Management: &Management{URL: server.URL, Client: server.Client()}, SiteID: "s", GatewayID: "gateway", Bypass: site.Bypass{Enabled: true, DNS: []string{"192.168.1.1"}}}
	interfaces, err := net.Interfaces()
	if err != nil {
		t.Fatal(err)
	}
	for _, iface := range interfaces {
		if iface.Flags&net.FlagLoopback != 0 {
			r.LANInterface = iface.Name
			break
		}
	}
	if err := r.Apply(t.Context()); err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	for _, user := range []string{"active", "expired", "deleting"} {
		enabled := user == "active"
		gid := "netgo:s:user:" + model.Hash(user)[:16]
		peers, ok := writes[gid]["peers"].([]any)
		if !ok || (enabled && (len(peers) != 1 || peers[0] != "live")) || (!enabled && len(peers) != 0) {
			t.Errorf("%s group %v", user, peers)
		}
		for _, kind := range []string{"policy:", "host:"} {
			name := "netgo:s:" + kind + model.Hash(user + ":lan")[:24]
			if writes[name]["enabled"] != enabled {
				t.Errorf("%s policy %v", name, writes[name])
			}
		}
	}
	groups, _ := writes["netgo:s:internet-dns"]["groups"].([]any)
	if len(groups) != 1 || groups[0] != "netgo:s:user:"+model.Hash("active")[:16] {
		t.Error("DNS membership", groups)
	}
	mu.Unlock()
	if !r.nextExpiry.Equal(future) {
		t.Fatal("wrong next account expiry", r.nextExpiry)
	}
	failPeers.Store(true)
	r.nextExpiry = now // cross the cached deadline with an unchanged revision
	if err := r.applyLatest(t.Context(), scheduledSync); err == nil {
		t.Fatal("cached past expiry")
	}
	check := func(want string) {
		t.Helper()
		rev, applied, message, err := db.PolicyStatus(t.Context())
		if err != nil || rev == 0 || rev != applied || message != want {
			t.Fatal(rev, applied, message, err)
		}
	}
	check("network reconciliation failed")
	failPeers.Store(false)
	if err := r.Ensure(t.Context()); err != nil {
		t.Fatal(err)
	}
	check("")
	cancelled, cancel := context.WithCancel(t.Context())
	cancel()
	r.observeFailure(cancelled, context.Canceled)
	check("")
}
