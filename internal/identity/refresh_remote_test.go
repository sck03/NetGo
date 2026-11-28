package identity

import (
	"context"
	"encoding/base64"
	"netgo/internal/model"
	"netgo/internal/store"
	"path/filepath"
	"testing"
	"time"
)

type cancelledRotation struct {
	*provider
	cancel context.CancelFunc
}

func (p *cancelledRotation) Refresh(ctx context.Context, token string) (Tokens, error) {
	result, err := p.provider.Refresh(ctx, token)
	p.cancel()
	return result, err
}

func TestRefreshRebindsRemoteIdentityWithoutChangingSignedClaims(t *testing.T) {
	path := filepath.Join(t.TempDir(), "refresh.db")
	db, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { db.Close() }()
	c := model.Credential{UserID: "u", DeviceID: "c", ExpiresAt: time.Now().Add(time.Hour)}
	key := base64.RawURLEncoding.EncodeToString(make([]byte, 32))
	wg := base64.StdEncoding.EncodeToString(make([]byte, 32))
	expiry := time.Now().Add(30 * time.Second).UTC()
	err = db.Update(func(s *model.State) error {
		s.Users["u"] = model.User{ID: "u"}
		s.Devices["c"] = model.Device{ID: "c", UserID: "u", PublicKey: key, WireGuardKey: wg}
		s.Devices["h"] = model.Device{ID: "h", UserID: "u"}
		s.Hosts["h"] = model.Host{ID: "h", Revision: 1}
		s.Credentials[model.Hash("old")] = c
		for _, state := range []string{"issued", "closed"} {
			s.RemoteSessions[state] = model.RemoteSession{ID: state, State: state, UserID: "u", ControllerID: "c", HostID: "h", ControllerAuth: model.Hash("old"), ExpiresAt: expiry, Sequence: 1}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	n := Native{Store: db, Provider: &cancelledRotation{&provider{nonce: "netgo:" + key + ":" + wg + ":nonce"}, cancel}}
	next, err := n.Refresh(ctx, c, "old", "refresh")
	if err != nil {
		t.Fatal(err)
	}
	s, err := db.View()
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := s.Credentials[model.Hash("old")]; ok {
		t.Fatal("old token retained")
	}
	issued := s.RemoteSessions["issued"]
	if issued.ControllerAuth != model.Hash(next.Token) || !issued.ExpiresAt.Equal(expiry) || issued.Sequence != 1 || issued.State != "issued" {
		t.Fatal("rotation changed ticket claims")
	}
	if s.RemoteSessions["closed"].ControllerAuth != model.Hash("old") || s.RemoteSessions["closed"].State != "closed" {
		t.Fatal("closed session rebound")
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	db, err = store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	n.Store = db
	again, err := n.Refresh(context.Background(), c, "old", "refresh")
	if err != nil || again.Token != next.Token {
		t.Fatal("lost reply was not recovered", err)
	}
	if _, _, _, err = db.Identity(context.Background(), model.Hash("old")); err == nil {
		t.Fatal("old token authorized business request")
	}
	if _, err = n.Refresh(context.Background(), c, "old", "different"); err == nil {
		t.Fatal("different refresh request recovered result")
	}
	if err = db.Update(func(s *model.State) error { return s.InvalidateUser("u") }); err != nil {
		t.Fatal(err)
	}
	if _, err = n.Refresh(context.Background(), c, "old", "refresh"); err == nil {
		t.Fatal("revoked credential recovered")
	}
}
