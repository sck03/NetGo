package operations

import (
	"netgo/internal/site"
	"testing"
)

func configuration() site.Config {
	return site.Config{Site: site.Profile{Name: "Test site", GatewayIP: "100.96.0.1", Protocol: 2, ID: "test", Origin: "https://site.test", Candidates: []site.Candidate{{ID: "local", Kind: "direct", Address: "site.test:443"}}}, Listen: "127.0.0.1:8081", Database: "/var/lib/netgo/netgo.db", ManagementURL: "http://127.0.0.1:8080", ManagementTokenFile: "/var/lib/netgo/management.json", NativeSecretFile: "/etc/netgo/native.secret", HelperSocket: "/run/netgo-helper/helper.sock", Interface: "wt0", LANInterface: "eth0", OverlayCIDR: "100.96.0.0/16", LeaseSeconds: 120}
}

func TestConfigurationPlanFencesRevisionAndIdentity(t *testing.T) {
	old := configuration()
	old.Site.ConfigRevision = 2
	next := old
	next.LeaseSeconds = 90
	plan, err := Plan("/etc/netgo/site.json", old, next)
	if err != nil || plan.NextSiteRevision != 3 || plan.RecoverySiteRevision != 4 || !plan.RequiresTemplateRender {
		t.Fatal(plan, err)
	}
	next.Site.ConfigRevision++
	if _, err = Plan("/etc/netgo/site.json", old, next); err == nil {
		t.Fatal("stale input accepted")
	}
	next = old
	next.ManagementTokenFile = "/other/token"
	if _, err = Plan("/etc/netgo/site.json", old, next); err == nil {
		t.Fatal("identity path changed")
	}
}
