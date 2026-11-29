package node

import (
	"context"
	"errors"
	"net/url"
	"netgo/internal/engine/netbird"
	"netgo/internal/site"
	"time"
)

// ImportCredential permits offline-expiry recovery without printing secrets.
func (m Manager) ImportCredential(source, config string) error {
	if source == "" {
		return errors.New("需要 --input 受保护的凭据 JSON")
	}
	c, err := site.Load(config)
	if err != nil {
		return err
	}
	credential, err := netbird.ReadCredential(source)
	if err != nil {
		return err
	}
	if !credential.ExpiresAt.After(time.Now().Add(time.Hour)) || credential.TokenID == "" {
		return errors.New("凭据已过期或缺少 token_id")
	}
	var setup SetupState
	if err = readJSON(m.path("/etc/netgo/setup.json"), &setup); err != nil {
		return err
	}
	if setup.AdminID != credential.UserID {
		return errors.New("管理身份与本站点所有者不一致")
	}
	client := &netbird.Management{URL: c.ManagementURL, Token: credential.Token, Client: localHTTP()}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	var token struct {
		ExpiresAt time.Time `json:"expiration_date"`
	}
	if _, err = client.Request(ctx, "GET", "/users/"+url.PathEscape(credential.UserID)+"/tokens/"+url.PathEscape(credential.TokenID), nil, &token); err != nil {
		return err
	}
	if !token.ExpiresAt.After(time.Now().Add(time.Hour)) {
		return errors.New("上游凭据即将过期")
	}
	credential.ExpiresAt = token.ExpiresAt
	credential.PreviousID = ""
	credential.PendingName = ""
	if err = netbird.WriteCredential(c.ManagementTokenFile, credential); err != nil {
		return err
	}
	return m.ownDataFile(c.ManagementTokenFile, "netgo")
}
