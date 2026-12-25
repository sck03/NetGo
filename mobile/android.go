//go:build android

package mobile

import (
	"context"
	"errors"
	sdk "github.com/netbirdio/netbird/client/android"
	"netgo/internal/client"
	"netgo/internal/engine/netbird"
	"netgo/internal/model"
	"netgo/internal/site"
	"os"
	"path/filepath"
	"strings"
)

// Platform supplies OS permissions, TUN ownership and encrypted device storage.
// The VPN service owns it; activities must never own the engine lifecycle.
type Platform interface {
	DeviceStore
	ConfigureInterface(address, address6 string, mtu int, dns, search, routes string) (int, error)
	UpdateAddr(address string) error
	ProtectSocket(fd int32) bool
	IFaces() (string, error)
	NetworkDNS() string
	ConfigureDNS(dns string) error
}
type androidBackend struct {
	engineState
	node                          *sdk.Client
	platform                      Platform
	root, device, config, ip, ip6 string
	internetDNS                   []string
}
type platformFiles struct{ config, root string }

func (p platformFiles) ConfigurationFilePath() string { return p.config }
func (p platformFiles) StateFilePath() string         { return filepath.Join(p.root, "network-state") }
func (p platformFiles) CacheDir() string              { return filepath.Join(p.root, "network-cache") }
func NewClient(root string, platform Platform, apiLevel int, deviceName string) (*Client, error) {
	if platform == nil || !filepath.IsAbs(root) || apiLevel < 31 {
		return nil, errors.New("invalid_mobile_platform")
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return nil, err
	}
	b := &androidBackend{platform: platform, root: root, device: deviceName}
	b.node = sdk.NewClient(apiLevel, deviceName, "NetGo/0.3.0", platform, platform, b)
	c := &Client{controller: &client.Controller{Root: filepath.Join(root, "profiles"), Vault: deviceStore{platform}, Engine: b}}
	c.closeNative = func() { b.node.Stop() }
	c.networkChange = func(available bool) {
		b.node.SetNetworkAvailable(available)
		if available {
			b.node.NotifyNetworkChange()
		}
	}
	return c, nil
}
func (b *androidBackend) auth(p site.Profile) (*sdk.Auth, error) {
	addresses, kinds := []string{}, []string{}
	for _, candidate := range p.Candidates {
		addresses = append(addresses, candidate.Address)
		kinds = append(kinds, candidate.Kind)
	}
	path := filepath.Join(b.root, "netbird-"+p.ID+".json")
	auth, err := sdk.NewNetGoAuth(path, p.Origin, p.CA, strings.Join(addresses, ";"), strings.Join(kinds, ";"), p.GatewayIP, p.LocalRelay)
	if err == nil {
		b.mu.Lock()
		b.config = path
		b.mu.Unlock()
	}
	return auth, err
}
func (b *androidBackend) ConfigureInternet(ctx context.Context, enabled bool, dns []string) error {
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
	return b.platform.ConfigureDNS(strings.Join(b.internetDNS, ";"))
}
func (b *androidBackend) Prepare(ctx context.Context, p site.Profile) (string, error) {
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
func (b *androidBackend) Login(ctx context.Context, p site.Profile, token string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	auth, err := b.auth(p)
	if err != nil {
		return err
	}
	if err = auth.NetGoLoginJWT(token, b.device); err != nil {
		return err
	}
	return ctx.Err()
}
func (b *androidBackend) dns() *sdk.DNSList {
	list := &sdk.DNSList{}
	for _, ip := range strings.Split(b.platform.NetworkDNS(), ";") {
		if ip != "" {
			_ = list.Add(ip)
		}
	}
	return list
}
func (b *androidBackend) Up(ctx context.Context, _ site.Profile) error {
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
	run := newEngineRun(nil)
	b.run = run
	b.ip, b.ip6 = "", ""
	files := platformFiles{b.config, b.root}
	env := sdk.NewEnvList()
	env.Put("NB_LAZY_CONN", "false")
	go func() {
		b.node.SetConnectionListener(run)
		err := b.node.RunWithoutLogin(files, b.dns(), b, env)
		b.node.SetConnectionListener(nil)
		run.finish(err)
	}()
	return nil
}
func (b *androidBackend) Down(ctx context.Context) error {
	return b.currentRun().stop(ctx, b.node.Stop)
}
func (b *androidBackend) Status(ctx context.Context, p site.Profile) (netbird.DataStatus, error) {
	if err := ctx.Err(); err != nil {
		return netbird.DataStatus{}, err
	}
	b.mu.Lock()
	out := netbird.DataStatus{State: "disconnected", Path: "negotiating", IP: strings.SplitN(b.ip, "/", 2)[0]}
	if b.run.online() {
		out.State = "connected"
	}
	b.mu.Unlock()
	if out.State != "connected" {
		return out, nil
	}
	peers := b.node.PeersList()
	for i := 0; i < peers.Size(); i++ {
		peer := peers.Get(i)
		out.ObservePeer(&p, peer.IP, peer.ConnStatus == sdk.ConnStatusConnected, peer.Relayed, peer.RelayAddress, peer.BytesRx, peer.BytesTx)
	}
	return out, nil
}
func (b *androidBackend) Routes(ctx context.Context, resources []model.Resource) error {
	return b.currentRun().selectRoutes(ctx, resources, func() ([]routeOption, error) {
		routes := b.node.Networks()
		if routes == nil {
			return nil, nil
		}
		options := make([]routeOption, routes.Size())
		for i := range options {
			route := routes.Get(i)
			options[i] = routeOption{route.Name, route.Network, route.IsSelected}
		}
		return options, nil
	}, b.node.SelectRoute, b.node.DeselectRoute)
}
func (b *androidBackend) SetInterfaceIP(ip string)   { b.mu.Lock(); b.ip = ip; b.mu.Unlock() }
func (b *androidBackend) SetInterfaceIPv6(ip string) { b.mu.Lock(); b.ip6 = ip; b.mu.Unlock() }
func (b *androidBackend) OnNetworkChanged(_ string)  { b.rebuildTun() }
func (b *androidBackend) OnReady()                   { b.rebuildTun() }
func (b *androidBackend) rebuildTun() {
	settings, err := b.node.GetTunSettings()
	if err != nil || settings == nil {
		return
	}
	b.mu.Lock()
	ip, ip6, run := b.ip, b.ip6, b.run
	dns := strings.Join(b.internetDNS, ";")
	b.mu.Unlock()
	if ip == "" || run.ended() {
		return
	}
	fd, err := b.platform.ConfigureInterface(ip, ip6, 1280, dns, settings.SearchDomains, settings.Routes)
	if err != nil || b.node.RenewTun(fd) != nil {
		run.interfaceFailed(b.node.Stop)
	}
}
