package identity

import (
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"netgo/internal/model"
	"testing"
	"time"
)

type checkedProvider struct {
	*provider
	checked chan struct{}
}

func (p *checkedProvider) UserActive(context.Context, string) error { close(p.checked); return nil }

func TestEnrollmentCancellationReleasesDatabaseWait(t *testing.T) {
	n, key, verifier, begin, p := nativeFixture(t)
	tx, err := n.Begin(begin)
	if err != nil {
		t.Fatal(err)
	}
	sign := func(text string) string { return base64.RawURLEncoding.EncodeToString(ed25519.Sign(key, []byte(text))) }
	if err = n.Complete(context.Background(), tx.ID, "alice", "correct-password", sign(Proof(tx))); err != nil {
		t.Fatal(err)
	}
	checked := make(chan struct{})
	n.Provider = &checkedProvider{p, checked}
	holding, release, writerDone := make(chan struct{}), make(chan struct{}), make(chan error, 1)
	go func() {
		writerDone <- n.Store.Update(func(*model.State) error { close(holding); <-release; return nil })
	}()
	<-holding
	defer func() {
		close(release)
		if err := <-writerDone; err != nil {
			t.Error(err)
		}
	}()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan error, 1)
	go func() {
		_, err := n.Exchange(ctx, tx.ID, verifier, sign(Proof(tx)+"\nexchange\n"+verifier))
		done <- err
	}()
	<-checked
	cancel()
	select {
	case err := <-done:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("cancelled enrollment: %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("cancelled enrollment still waits for database writer")
	}
}
