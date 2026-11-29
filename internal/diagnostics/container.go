package diagnostics

import (
	"context"
	"net"
	"net/http"
	"net/url"
	"netgo/internal/engine/netbird"
	"netgo/internal/site"
	"time"
)

func containerChecks(ctx context.Context, c site.Config) []Check {
	checks := []Check{}
	add := func(name string, err error) {
		status, detail := "PASS", "运行依赖检查通过。"
		if err != nil {
			status, detail = "FAIL", "运行依赖不可用，请检查对应容器日志。"
		}
		checks = append(checks, Check{Name: name, Status: status, Detail: detail})
	}
	probe, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()
	conn, err := (&net.Dialer{}).DialContext(probe, "unix", c.HelperSocket)
	if conn != nil {
		conn.Close()
	}
	add("helper_ipc", err)
	m, err := netbird.NewManagement(c.ManagementURL, c.ManagementTokenFile, &http.Client{Timeout: 3 * time.Second})
	if err == nil {
		var peer struct {
			Connected bool `json:"connected"`
		}
		_, err = m.Request(probe, "GET", "/peers/"+url.PathEscape(c.Site.GatewayPeerID), nil, &peer)
		if err == nil && !peer.Connected {
			err = context.DeadlineExceeded
		}
	}
	add("management_and_router", err)
	return checks
}
