package node

import (
	"context"
	"errors"
	"net"
	"net/url"
	"netgo/internal/engine/netbird"
	"netgo/internal/operations"
	"netgo/internal/site"
	"path/filepath"
	"strings"
	"time"
)

func (m Manager) container() bool {
	state, err := m.installation()
	return err == nil && state.Owner == Owner && state.Runtime == "compose"
}
func (m Manager) compose(args ...string) ([]byte, error) {
	prefix := []string{"compose", "--profile", "managed", "--project-name", "netgo", "--env-file", filepath.Join(m.base(), "container.env"), "--file", filepath.Join(m.base(), "compose.yml")}
	return m.command("docker", append(prefix, args...)...)
}

// The Docker socket stays on the host. Application containers cannot change
// their own capabilities or manipulate other services.
func (m Manager) containerService(args []string) ([]byte, error) {
	if len(args) == 0 {
		return nil, errors.New("service action required")
	}
	action := args[0]
	if action == "daemon-reload" {
		return nil, nil
	}
	units := []string{}
	for _, arg := range args[1:] {
		if !strings.HasPrefix(arg, "-") {
			units = append(units, strings.TrimSuffix(arg, ".service"))
		}
	}
	for _, unit := range units {
		if unit == "netgo-bypass" {
			switch action {
			case "start", "restart":
				c, err := m.config()
				if err != nil {
					return nil, err
				}
				if err = m.ApplyNetwork(&c); err != nil {
					return nil, err
				}
			case "stop":
				if err := m.NetworkRemove(); err != nil {
					return nil, err
				}
			}
			continue
		}
		if unit == "netgo-relay-redirect" {
			if action == "start" || action == "restart" {
				if _, err := m.command("nft", "-f", filepath.Join(m.etc(), "relay-port.nft")); err != nil {
					return nil, err
				}
			} else if action == "stop" {
				if err := m.removeTable("netgo_relay"); err != nil {
					return nil, err
				}
			}
			continue
		}
		switch action {
		case "enable", "disable": // restart policy belongs to the Compose definition
		case "start", "restart":
			command := []string{"up", "-d", "--no-deps"}
			if action == "restart" {
				command = append(command, "--force-recreate")
			}
			command = append(command, unit)
			if _, err := m.compose(command...); err != nil {
				return nil, err
			}
		case "stop":
			if _, err := m.compose("stop", unit); err != nil {
				return nil, err
			}
		case "is-active", "is-enabled":
			b, err := m.compose("ps", "--status", "running", "--quiet", unit)
			if err != nil {
				return nil, err
			}
			if strings.TrimSpace(string(b)) == "" {
				return nil, errors.New("container not running")
			}
		case "reload":
			if unit == "netgo-caddy" {
				if _, err := m.compose("exec", "-T", unit, "/opt/netgo/upstream/caddy", "reload", "--config", "/etc/netgo/Caddyfile", "--adapter", "caddyfile"); err != nil {
					return nil, err
				}
			} else if _, err := m.compose("restart", unit); err != nil {
				return nil, err
			}
		default:
			return nil, errors.New("unsupported container service action")
		}
	}
	return nil, nil
}

// ContainerProbe checks the product, authenticated upstream, routing peer and
// helper IPC without changing state or requiring host service-management access.
func ContainerProbe(c site.Config) error {
	client := localHTTP()
	client.Timeout = 3 * time.Second
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	if err := operations.Health(ctx, c); err != nil {
		return err
	}
	management, err := netbird.NewManagement(c.ManagementURL, c.ManagementTokenFile, client)
	if err != nil {
		return err
	}
	var peer struct {
		Connected bool `json:"connected"`
	}
	if _, err = management.Request(ctx, "GET", "/peers/"+url.PathEscape(c.Site.GatewayPeerID), nil, &peer); err != nil {
		return err
	}
	if !peer.Connected {
		return errors.New("routing peer disconnected")
	}
	conn, err := (&net.Dialer{}).DialContext(ctx, "unix", c.HelperSocket)
	if err != nil {
		return err
	}
	return conn.Close()
}
