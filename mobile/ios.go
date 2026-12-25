//go:build ios

package mobile

import (
	"context"
	"encoding/json"
	"errors"
	sdk "github.com/netbirdio/netbird/client/ios/NetBirdSDK"
	"netgo/internal/client"
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
)

type Platform interface {
	DeviceStore
	TunnelFD() int
	InterfaceName() string
	ConfigureNetwork(address, address6, dns, routes string) error
}
type iosBackend struct {
	engineState
	configMu sync.Mutex
	applied  struct {
		node     *sdk.Client
		settings [4]string
	}
	node                          *sdk.Client
	platform                      Platform
	root, device, config, ip, ip6 string
	internetDNS                   []string
}

func NewClient(root string, platform Platform, apiLevel int, deviceName string) (*Client, error) {
	if platform == nil || !filepath.IsAbs(root) || apiLevel < 17 {
		return nil, errors.New("invalid_apple_platform")
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return nil, err
	}
	b := &iosBackend{root: root, platform: platform, device: deviceName}
	c := &Client{controller: &client.Controller{Root: filepath.Join(root, "profiles"), Vault: deviceStore{platform}, Engine: b}}
	c.closeNative = func() {
		b.mu.Lock()
		node := b.node
		b.mu.Unlock()
		if node != nil {
			node.Stop()
		}
	}
	c.networkChange = func(available bool) {
		b.mu.Lock()
		node := b.node
		b.mu.Unlock()
		if node != nil {
			node.SetNetworkAvailable(available)
			if available {
				node.NotifyNetworkChange()
			}
		}
	}
	return c, nil
}
func (b *iosBackend) auth(p site.Profile) (*sdk.Auth, error) {
	addresses, kinds := []string{}, []string{}
	for _, candidate := range p.Candidates {
		addresses = append(addresses, candidate.Address)
		kinds = append(kinds, candidate.Kind)
	}
	b.config = filepath.Join(b.root, "netbird-"+p.ID+".json")
	return sdk.NewNetGoAuth(b.config, p.Origin, p.CA, strings.Join(addresses, ";"), strings.Join(kinds, ";"), p.GatewayIP, p.LocalRelay)
}
func (b *iosBackend) ConfigureInternet(ctx context.Context, enabled bool, dns []string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if enabled && len(dns) == 0 {
		return errors.New("internet_not_configured")
	}
	if err := site.ValidateDNS(dns); err != nil {
		return err
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.internetDNS = nil
	if enabled {
		b.internetDNS = append([]string(nil), dns...)
	}
	return nil
}
func (b *iosBackend) Prepare(ctx context.Context, p site.Profile) (string, error) {
	if err := b.Down(ctx); err != nil {
		return "", err
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	auth, err := b.auth(p)
	if err != nil {
		return "", err
	}
	return auth.NetGoPublicKey()
}
func (b *iosBackend) Login(ctx context.Context, p site.Profile, token string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	auth, err := b.auth(p)
	if err != nil {
		return err
	}
	return auth.NetGoLoginJWT(token, b.device)
}
func (b *iosBackend) Up(ctx context.Context, _ site.Profile) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if !b.run.ended() {
		return nil
	}
	if b.config == "" {
		return errors.New("network_not_prepared")
	}
	fd, err := syscall.Dup(b.platform.TunnelFD())
	if err != nil {
		return err
	}
	b.node = sdk.NewClient(b.config, filepath.Join(b.root, "network-state"), filepath.Join(b.root, "network-cache"), "console", b.device, "17", "iOS", b, b)
	node := b.node
	run := newEngineRun(b.configure)
	b.run = run
	b.ip, b.ip6 = "", ""
	env := sdk.NewEnvList()
	env.Put("NB_LAZY_CONN", "false")
	go func() {
		node.SetConnectionListener(run)
		err := node.Run(int32(fd), b.platform.InterfaceName(), env)
		node.SetConnectionListener(nil)
		run.finish(err)
	}()
	return nil
}
func (b *iosBackend) Down(ctx context.Context) error {
	b.mu.Lock()
	node, run := b.node, b.run
	b.mu.Unlock()
	if node == nil {
		return nil
	}
	return run.stop(ctx, node.StopWithoutWait)
}
func (b *iosBackend) Status(ctx context.Context, p site.Profile) (netbird.DataStatus, error) {
	if err := ctx.Err(); err != nil {
		return netbird.DataStatus{}, err
	}
	b.mu.Lock()
	node, connected, ip := b.node, b.run.online(), b.ip
	b.mu.Unlock()
	out := netbird.DataStatus{State: "disconnected", Path: "negotiating", IP: strings.SplitN(ip, "/", 2)[0]}
	if connected {
		out.State = "connected"
	}
	if node == nil || !connected {
		return out, nil
	}
	out.StatsStale = node.RefreshWireGuardStats() != nil
	details := node.GetStatusDetails()
	for n := 0; n < details.Size(); n++ {
		peer := details.Get(n)
		out.ObservePeer(&p, peer.IP, strings.EqualFold(peer.ConnStatus, "connected"), peer.Relayed, peer.RelayAddress, peer.BytesRx, peer.BytesTx)
	}
	return out, nil
}
func (b *iosBackend) Routes(ctx context.Context, resources []model.Resource) error {
	b.mu.Lock()
	node, run := b.node, b.run
	b.mu.Unlock()
	if node == nil {
		return errors.New("network_not_ready")
	}
	return run.selectRoutes(ctx, resources, func() ([]routeOption, error) {
		routes, err := node.GetRoutesSelectionDetails()
		if err != nil || routes == nil {
			return nil, err
		}
		options := make([]routeOption, routes.Size())
		for i := range options {
			route := routes.Get(i)
			options[i] = routeOption{route.ID, route.Network, route.Selected}
		}
		return options, nil
	}, node.SelectRoute, node.DeselectRoute)
}
func (b *iosBackend) configure() {
	b.configMu.Lock()
	defer b.configMu.Unlock()
	b.mu.Lock()
	node, ip, ip6, run := b.node, b.ip, b.ip6, b.run
	dnsBytes, _ := json.Marshal(map[string]any{"Servers": b.internetDNS})
	dns := string(dnsBytes)
	b.mu.Unlock()
	if node == nil || ip == "" || run.ended() {
		return
	}
	routes, err := node.GetRoutesSelectionDetails()
	if err != nil || routes == nil {
		return
	}
	selected := []string{}
	for n := 0; n < routes.Size(); n++ {
		r := routes.Get(n)
		if r.Selected {
			selected = append(selected, r.Network)
		}
	}
	settings := [4]string{ip, ip6, dns, strings.Join(selected, ";")}
	if b.applied.node == node && b.applied.settings == settings {
		return
	}
	if err := b.platform.ConfigureNetwork(ip, ip6, dns, settings[3]); err != nil {
		run.interfaceFailed(node.StopWithoutWait)
		return
	}
	b.applied.node, b.applied.settings = node, settings
}

// NetGo configures site/system resolvers through its explicit DNS policy.
func (b *iosBackend) ApplyDns(_ string) { b.configure() }
func (b *iosBackend) SetInterfaceIP(value string) {
	b.mu.Lock()
	b.ip = value
	b.mu.Unlock()
	b.configure()
}
func (b *iosBackend) SetInterfaceIPv6(value string) {
	b.mu.Lock()
	b.ip6 = value
	b.mu.Unlock()
	b.configure()
}
func (b *iosBackend) OnNetworkChanged(string) { b.configure() }
