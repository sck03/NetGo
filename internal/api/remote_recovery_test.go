package api

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"netgo/internal/identity"
	"netgo/internal/model"
	"netgo/internal/remote"
	"netgo/internal/session"
	"netgo/internal/site"
	"netgo/internal/store"
	"strconv"
	"testing"
	"time"
)

type recoveryPeers map[string]session.Binding

func (p recoveryPeers) Verify(_ context.Context, id string) (session.Binding, error) {
	return p[id], nil
}

func TestRemoteAcquirePolicyRecovery(t *testing.T) {
	for _, outcome := range []string{"recovery", "expired", "revoked"} {
		t.Run(outcome, func(t *testing.T) {
			db, err := store.Open(":memory:")
			if err != nil {
				t.Fatal(err)
			}
			defer db.Close()
			now := time.Now().UTC()
			pub, key, _ := ed25519.GenerateKey(rand.Reader)
			hp, _, _ := ed25519.GenerateKey(rand.Reader)
			_, sign, _ := ed25519.GenerateKey(rand.Reader)
			token := "audit-controller-token"
			credential := model.Credential{TokenHash: model.Hash(token), UserID: "user", DeviceID: "controller", ExpiresAt: now.Add(time.Hour)}
			peers := recoveryPeers{"pc": {ID: "pc", UserID: "user", IP: "100.96.0.2", PublicKey: "wc", Connected: true}, "ph": {ID: "ph", UserID: "owner", IP: "100.96.0.3", PublicKey: "wh", Connected: true}}
			err = db.Update(func(st *model.State) error {
				st.Users["user"] = model.User{ID: "user", Role: "user", MaxDevices: 3, MaxSessions: 3, MaxRemoteSessions: 3}
				st.Users["owner"] = model.User{ID: "owner", Role: "user", MaxDevices: 3, MaxSessions: 3, MaxRemoteSessions: 3}
				st.Devices["controller"] = model.Device{ID: "controller", UserID: "user", PublicKey: base64.RawURLEncoding.EncodeToString(pub), WireGuardKey: "wc", PeerID: "pc", IP: "100.96.0.2"}
				st.Devices["host"] = model.Device{ID: "host", UserID: "owner", PublicKey: base64.RawURLEncoding.EncodeToString(hp), WireGuardKey: "wh", PeerID: "ph", IP: "100.96.0.3"}
				st.Credentials[credential.TokenHash] = credential
				st.Leases["lc"] = model.Lease{ID: "lc", UserID: "user", DeviceID: "controller", PeerID: "pc", IP: "100.96.0.2", Generation: 1, ExpiresAt: now.Add(time.Minute)}
				st.Leases["lh"] = model.Lease{ID: "lh", UserID: "owner", DeviceID: "host", PeerID: "ph", IP: "100.96.0.3", Generation: 1, ExpiresAt: now.Add(time.Minute)}
				st.Hosts["host"] = model.Host{ID: "host", Name: "Host", Platform: "windows", Boot: base64.RawURLEncoding.EncodeToString(bytes.Repeat([]byte{7}, 16)), TransportKey: base64.RawURLEncoding.EncodeToString(hp), Port: 29990, Enabled: true, Capabilities: 1, Revision: 1, LastSeen: now}
				id := model.Hash("user:host")
				st.RemoteGrants[id] = model.RemoteGrant{ID: id, UserID: "user", HostID: "host", Capabilities: 1, Revision: 1}
				return nil
			})
			if err != nil {
				t.Fatal(err)
			}
			reconciles := 0
			server := Server{Store: db, Remote: &remote.Manager{Store: db, SiteID: "site", Key: sign, Peers: peers, Now: func() time.Time { return now }}, Config: site.Config{Site: site.Profile{Origin: "https://site.test"}}, Reconcile: func(context.Context) error {
				reconciles++
				if reconciles == 1 {
					return model.ErrControlUnavailable
				}
				return nil
			}}
			handler := server.Handler()
			path := "/netgo/v2/remote/sessions"
			body := []byte(`{"host_id":"host","generation":1,"capabilities":1}`)

			request := func() *httptest.ResponseRecorder {
				r := httptest.NewRequest(http.MethodPost, path, bytes.NewReader(body))
				stamp := strconv.FormatInt(time.Now().Unix(), 10)
				nonce := model.ID()
				r.Header.Set("X-NetGo-Protocol", "2")
				r.Header.Set("Authorization", "Bearer "+token)
				r.Header.Set("Idempotency-Key", "recovery-operation-0001")
				r.Header.Set("X-NetGo-Time", stamp)
				r.Header.Set("X-NetGo-Nonce", nonce)
				r.Header.Set("X-NetGo-Signature", base64.RawURLEncoding.EncodeToString(ed25519.Sign(key, []byte(identity.SignatureMessage(http.MethodPost, path, stamp, nonce, body, token)))))
				response := httptest.NewRecorder()
				handler.ServeHTTP(response, r)
				return response
			}
			first := request()
			if first.Code != http.StatusServiceUnavailable || bytes.Contains(first.Body.Bytes(), []byte(`"ticket"`)) {
				t.Fatal("failed policy returned authorization", first.Code, first.Body.String())
			}
			state, err := db.View()
			if err != nil {
				t.Fatal(err)
			}
			if len(state.RemoteSessions) != 1 || len(state.RemoteOperations) != 1 {
				t.Fatal("lost issued reservation")
			}
			var issued model.RemoteSession
			for _, r := range state.RemoteSessions {
				issued = r
			}
			if issued.State != "issued" {
				t.Fatal("transient policy failure closed the reservation")
			}
			switch outcome {
			case "expired":
				now = issued.ExpiresAt.Add(time.Second)
			case "revoked":
				if err := db.Update(func(st *model.State) error { delete(st.RemoteGrants, issued.GrantID); return nil }); err != nil {
					t.Fatal(err)
				}
			}
			second := request()
			if outcome != "recovery" {
				if second.Code != http.StatusConflict || reconciles != 1 {
					t.Fatal("invalid authorization revived by retry", second.Code, reconciles)
				}
				return
			}
			for _, response := range []*httptest.ResponseRecorder{second, request()} {
				if response.Code != http.StatusCreated {
					t.Fatal("retry failed", response.Code, response.Body.String())
				}
				var result remote.Authorization
				if err := json.Unmarshal(response.Body.Bytes(), &result); err != nil {
					t.Fatal(err)
				}
				if result.Session.ID != issued.ID || result.Session.Sequence != issued.Sequence || !result.Session.ExpiresAt.Equal(issued.ExpiresAt) || result.Ticket == "" {
					t.Fatal("retry extended or replaced the operation", result.Session)
				}
			}
			if reconciles != 3 {
				t.Fatal("retry skipped policy application", reconciles)
			}
			state, err = db.View()
			if err != nil {
				t.Fatal(err)
			}
			if len(state.RemoteSessions) != 1 || len(state.RemoteOperations) != 1 {
				t.Fatal("retry duplicated the operation")
			}
		})
	}
}
