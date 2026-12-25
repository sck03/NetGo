package client

import (
	"context"
	"encoding/json"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"netgo/internal/engine/netbird"
	"netgo/internal/identity"
	"netgo/internal/model"
	"netgo/internal/protocol"
	"netgo/internal/site"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

type recoveringEngine struct{ starts, waits atomic.Int32 }

func (*recoveringEngine) Prepare(context.Context, site.Profile) (string, error) { return "key", nil }
func (*recoveringEngine) Login(context.Context, site.Profile, string) error     { return nil }
func (e *recoveringEngine) Up(context.Context, site.Profile) error              { e.starts.Add(1); return nil }
func (*recoveringEngine) Down(context.Context) error                            { return nil }
func (*recoveringEngine) Routes(context.Context, []model.Resource) error        { return nil }
func (e *recoveringEngine) WaitConnected(context.Context, site.Profile) error {
	e.waits.Add(1)
	return nil
}
func (e *recoveringEngine) Status(context.Context, site.Profile) (netbird.DataStatus, error) {
	state := "Disconnected"
	if e.starts.Load() > 1 {
		state = "Connected"
	}
	return netbird.DataStatus{State: state}, nil
}

func TestConnectionRecoversEngineBeforeDueRenewal(t *testing.T) {
	engine := &recoveringEngine{}
	var profile site.Profile
	renewed := make(chan bool, 1)
	lease := model.Lease{ID: "lease", Generation: 1, ExpiresAt: time.Now().Add(35 * time.Second), Resources: []model.Resource{}}
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var result any = map[string]bool{}
		switch r.URL.Path {
		case "/netgo/v2/health":
			result = protocol.Health{Protocol: 2, SiteID: "recovery", Capabilities: protocol.Capabilities(), ServerUnix: time.Now().Unix()}
		case "/netgo/v2/site":
			result = profile
		case "/netgo/v2/auth/transactions":
			result = identity.Transaction{ID: "tx"}
		case "/netgo/v2/auth/transactions/tx/complete":
		case "/netgo/v2/auth/transactions/tx/exchange":
			result = identity.Result{Token: "token", IDToken: "jwt", ExpiresAt: time.Now().Add(time.Hour)}
		case "/netgo/v2/peer":
			result = map[string]string{"ID": "peer"}
		case "/netgo/v2/sessions":
			result = lease
		case "/netgo/v2/sessions/lease":
		case "/netgo/v2/sessions/lease/renew":
			recovered := engine.starts.Load() > 1 && engine.waits.Load() == engine.starts.Load()
			renewed <- recovered
			if !recovered {
				w.WriteHeader(http.StatusForbidden)
				result = map[string]string{"error": "forbidden"}
			} else {
				result = lease
			}
		default:
			t.Errorf("unexpected request: %s", r.URL.Path)
		}
		_ = json.NewEncoder(w).Encode(result)
	}))
	defer server.Close()
	profile = site.Profile{ID: "recovery", Name: "Recovery", Protocol: 2, GatewayIP: "100.96.0.1", Origin: server.URL,
		CA:         string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: server.Certificate().Raw})),
		Candidates: []site.Candidate{{ID: "direct", Kind: "direct", Address: strings.TrimPrefix(server.URL, "https://")}}}
	c := &Controller{Root: t.TempDir(), Vault: loginVault{}, Engine: engine, status: Status{Generation: 1}}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	done := make(chan error, 1)
	go func() { password := "test"; done <- c.run(ctx, 1, profile, "user", &password, false, false) }()
	select {
	case recovered := <-renewed:
		cancel()
		<-done
		if !recovered {
			t.Fatal("renewal reached authority before engine recovery")
		}
	case err := <-done:
		t.Fatalf("connection stopped before renewal: %v", err)
	case <-ctx.Done():
		<-done
		t.Fatal("connection did not recover within two maintenance ticks")
	}
}
