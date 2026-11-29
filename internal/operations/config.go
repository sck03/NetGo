// Package operations coordinates bounded, reviewable Linux configuration changes.
package operations

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"netgo/internal/gateway"
	"netgo/internal/protocol"
	"netgo/internal/site"
	"os/exec"
	"reflect"
	"time"
)

type Command func(context.Context, string, ...string) error

func Exec(ctx context.Context, name string, args ...string) error {
	// Command output may contain private configuration. Report only the operation.
	if err := exec.CommandContext(ctx, name, args...).Run(); err != nil {
		return fmt.Errorf("%s failed: %w", name, err)
	}
	return nil
}

type ConfigPlan struct {
	SiteID                 string   `json:"site_id"`
	CurrentSiteRevision    uint64   `json:"current_site_revision"`
	NextSiteRevision       uint64   `json:"next_site_revision"`
	RecoverySiteRevision   uint64   `json:"recovery_site_revision"`
	Changed                []string `json:"changed_fields"`
	OwnedFiles             []string `json:"owned_files"`
	Services               []string `json:"restart_services"`
	GatewayRules           string   `json:"empty_lease_rules"`
	RequiresReconnect      bool     `json:"requires_reconnect"`
	RequiresTemplateRender bool     `json:"requires_template_render"`
}

func Plan(path string, old, next site.Config) (ConfigPlan, error) {
	var result ConfigPlan
	if err := next.Validate(); err != nil {
		return result, err
	}
	if old.Site.ConfigRevision != next.Site.ConfigRevision || old.Site.ConfigRevision >= site.MaxConfigRevision-1 {
		return result, errors.New("configuration revision changed; reload before applying")
	}
	if old.Site.ID != next.Site.ID || old.Database != next.Database || old.ManagementURL != next.ManagementURL || old.ManagementTokenFile != next.ManagementTokenFile || old.NativeSecretFile != next.NativeSecretFile || old.HelperSocket != next.HelperSocket || old.Interface != next.Interface || old.LANInterface != next.LANInterface || old.OverlayCIDR != next.OverlayCIDR {
		return result, errors.New("identity/database/secret/interface changes require a new installation")
	}
	rules, err := gateway.RenderBypass(next.Interface, next.LANInterface, next.OverlayCIDR, next.LocalCIDRs, next.Bypass, nil, time.Now())
	if err != nil {
		return result, err
	}
	before, after := reflect.ValueOf(old), reflect.ValueOf(next)
	for i := 0; i < before.NumField(); i++ {
		if !reflect.DeepEqual(before.Field(i).Interface(), after.Field(i).Interface()) {
			result.Changed = append(result.Changed, before.Type().Field(i).Name)
		}
	}
	result.SiteID = next.Site.ID
	result.CurrentSiteRevision, result.NextSiteRevision = old.Site.ConfigRevision, old.Site.ConfigRevision+1
	result.RecoverySiteRevision = old.Site.ConfigRevision + 2
	result.OwnedFiles = []string{path}
	result.Services = []string{"netbird-server", "netbird-relay", "netgo-caddy", "netgo-router", "netgo-helper", "netgo-server"}
	result.GatewayRules = rules
	result.RequiresReconnect = len(result.Changed) > 0
	result.RequiresTemplateRender = len(result.Changed) > 0
	return result, nil
}

func Health(ctx context.Context, c site.Config) error {
	cl := &http.Client{Timeout: 3 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return errors.New("redirect forbidden") }}
	req, err := http.NewRequestWithContext(ctx, "GET", "http://"+c.Listen+"/netgo/v2/health", nil)
	if err != nil {
		return err
	}
	resp, err := cl.Do(req)
	if err != nil {
		return errors.New("local control health unavailable")
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return errors.New("local control health failed")
	}
	var h protocol.Health
	if err := json.NewDecoder(http.MaxBytesReader(nil, resp.Body, 4096)).Decode(&h); err != nil {
		return errors.New("invalid local control health")
	}
	return h.Validate(c.Site.ID)
}
func waitHealth(ctx context.Context, check func(context.Context, site.Config) error, c site.Config) error {
	var err error
	for attempt := 0; attempt < 10; attempt++ {
		if err = check(ctx, c); err == nil {
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(time.Second):
		}
	}
	return err
}
