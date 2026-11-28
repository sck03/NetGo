package identity

import (
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"netgo/internal/model"
	"strings"
	"time"
)

type Refresher interface {
	Refresh(context.Context, string) (Tokens, error)
}

func (n *Native) Refresh(ctx context.Context, c model.Credential, oldToken, refresh string) (Result, error) {
	p, ok := n.Provider.(Refresher)
	if !ok || refresh == "" || len(refresh) > 16384 {
		return Result{}, errors.New("refresh unavailable")
	}
	release, ok := n.refreshing.Try(model.Hash(oldToken))
	if !ok {
		return Result{}, model.ErrControlUnavailable
	}
	defer release()
	current, user, device, err := n.Store.Identity(ctx, model.Hash(oldToken))
	recovering := errors.Is(err, model.ErrUnauthorized)
	if recovering {
		current, user, device, err = n.Store.RefreshIdentity(ctx, model.Hash(oldToken))
	}
	if err != nil {
		return Result{}, model.ControlFailure(err)
	}
	if current.UserID != c.UserID || current.DeviceID != c.DeviceID || device.UserID != c.UserID || device.DeletePending || !user.Active(time.Now()) || !time.Now().Before(current.ExpiresAt) {
		return Result{}, model.ErrUnauthorized
	}
	if e := n.Provider.UserActive(ctx, c.UserID); e != nil {
		return Result{}, model.ControlFailure(e)
	}
	box, err := refreshCipher(oldToken, refresh)
	if err != nil {
		return Result{}, err
	}
	if recovering {
		data := current.Recovery.Response
		if len(data) < box.NonceSize() {
			return Result{}, model.ErrUnauthorized
		}
		plain, err := box.Open(nil, data[:box.NonceSize()], data[box.NonceSize():], []byte(c.DeviceID))
		if err != nil {
			return Result{}, model.ErrUnauthorized
		}
		defer clear(plain)
		var result Result
		if err = json.Unmarshal(plain, &result); err != nil || model.Hash(result.Token) != current.TokenHash {
			return Result{}, model.ErrUnauthorized
		}
		// Recheck after upstream IO; concurrent revocation must not recover a token.
		current, user, device, err = n.Store.RefreshIdentity(ctx, model.Hash(oldToken))
		if err != nil {
			return Result{}, model.ControlFailure(err)
		}
		if current.TokenHash != model.Hash(result.Token) || !user.Active(time.Now()) || device.DeletePending || device.UserID != c.UserID || !time.Now().Before(current.ExpiresAt) {
			return Result{}, model.ErrUnauthorized
		}
		result.User = user
		return result, nil
	}
	t, e := p.Refresh(ctx, refresh)
	if e != nil {
		return Result{}, e
	}
	result := Result{Token: model.ID(), IDToken: t.IDToken, RefreshToken: t.RefreshToken, ExpiresAt: t.Expiry, DeviceID: c.DeviceID}
	// The upstream token has rotated. Persist its recoverable response even if
	// the caller disconnected, but never wait indefinitely for the database.
	commitCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
	defer cancel()
	e = n.Store.CredentialUpdate(commitCtx, c.UserID, c.DeviceID, model.Hash(oldToken), func(st *model.State) error {
		existing, ok := st.Credentials[model.Hash(oldToken)]
		if !ok || existing.DeviceID != c.DeviceID || existing.UserID != c.UserID || !time.Now().Before(existing.ExpiresAt) {
			return model.ErrUnauthorized
		}
		d := st.Devices[c.DeviceID]
		parts := strings.Split(t.Nonce, ":")
		u := st.Users[c.UserID]
		if d.DeletePending || t.Subject != u.ID || !u.Active(time.Now()) || !time.Now().Before(t.Expiry) || len(parts) != 4 || parts[0] != "netgo" || parts[1] != d.PublicKey || parts[2] != d.WireGuardKey {
			return model.ErrForbidden
		}
		if !u.ExpiresAt.IsZero() && u.ExpiresAt.Before(result.ExpiresAt) {
			result.ExpiresAt = u.ExpiresAt
		}
		result.User = u
		plain, err := json.Marshal(result)
		if err != nil {
			return err
		}
		defer clear(plain)
		nonce := make([]byte, box.NonceSize())
		if _, err = rand.Read(nonce); err != nil {
			return err
		}
		until := time.Now().UTC().Add(2 * time.Minute)
		if result.ExpiresAt.Before(until) {
			until = result.ExpiresAt
		}
		recovery := &model.RefreshRecovery{PreviousHash: model.Hash(oldToken), Until: until, Response: box.Seal(nonce, nonce, plain, []byte(c.DeviceID))}
		delete(st.Credentials, model.Hash(oldToken))
		st.Credentials[model.Hash(result.Token)] = model.Credential{UserID: u.ID, DeviceID: d.ID, ExpiresAt: result.ExpiresAt, Recovery: recovery}
		// A signed rotation keeps the same authenticated device. Rebind active
		// authorizations atomically; logout and unrelated credentials cannot revive them.
		for id, remote := range st.RemoteSessions {
			if remote.State != "closed" && remote.ControllerAuth == model.Hash(oldToken) && remote.ControllerID == d.ID && remote.UserID == u.ID {
				remote.ControllerAuth = model.Hash(result.Token)
				st.RemoteSessions[id] = remote
			}
		}
		result.User = u
		st.Record(u.ID, "auth.refresh", d.ID)
		return nil
	})
	return result, e
}

func refreshCipher(token, refresh string) (cipher.AEAD, error) {
	key := sha256.Sum256([]byte("netgo-refresh-result-v1\x00" + token + "\x00" + refresh))
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}
