package remote

import (
	"crypto/ed25519"
	"encoding/base64"
	"netgo/internal/model"
	"netgo/internal/remote/ticket"
	"testing"
)

// Two devices share the same overlay without LAN resources. Each direction
// needs its own grant, and releasing one must leave the other renewable.
func TestSimultaneousViewerAndHost(t *testing.T) {
	for name, owner := range map[string]string{"same-account": "user", "different-accounts": "owner"} {
		t.Run(name, func(t *testing.T) {
			ctx := t.Context()
			f := setupWithOwner(t, owner)
			local := model.Host{ID: f.c.DeviceID, Name: "Desktop", Platform: "linux", Boot: f.boot,
				TransportKey: base64.RawURLEncoding.EncodeToString(f.controller.Public().(ed25519.PublicKey)), Port: 29990,
				Enabled: true, Capabilities: ticket.CapabilityView, RequireConsent: true}
			if _, err := f.m.Register(ctx, f.c, local); err != nil {
				t.Fatal(err)
			}
			if _, err := f.m.Grant(ctx, f.c, model.RemoteGrant{UserID: owner, HostID: local.ID, Capabilities: ticket.CapabilityView}); err != nil {
				t.Fatal(err)
			}
			outgoing := f.acquire(t)
			if _, err := f.m.Consume(ctx, f.h, outgoing.Session.ID, 1, f.boot, proof(t, outgoing, f.controller)); err != nil {
				t.Fatal(err)
			}
			incoming, err := f.m.Acquire(ctx, f.h, Request{HostID: local.ID, Generation: 1, Capabilities: ticket.CapabilityView}, "reverse-operation-012345")
			if err != nil {
				t.Fatal(err)
			}
			if _, err := f.m.Consume(ctx, f.c, incoming.Session.ID, 1, local.Boot, proof(t, incoming, f.hostKey)); err != nil {
				t.Fatal(err)
			}
			if err := f.m.Revoke(ctx, f.c, outgoing.Session.ID); err != nil {
				t.Fatal(err)
			}
			if _, err := f.m.Renew(ctx, f.h, incoming.Session.ID, 1); err != nil {
				t.Fatalf("stopping viewer interrupted local sharing: %v", err)
			}
		})
	}
}
