package client

import (
	"context"
	"encoding/json"
	"netgo/internal/model"
	"os"
	"testing"
	"time"
)

func TestSharedConnectionContract(t *testing.T) {
	data, err := os.ReadFile("../../tests/contracts/connection.json")
	if err != nil {
		t.Fatal(err)
	}
	var fixture struct {
		Refresh []struct {
			Name                         string
			Now, Previous, Expires, Next int64
		}
		States []struct {
			State         string
			Active, Ready bool
		}
		Paths []struct {
			Method, Path string
			Allow        bool
		}
	}
	if err = json.Unmarshal(data, &fixture); err != nil {
		t.Fatal(err)
	}
	for _, tc := range fixture.Refresh {
		got := nextRefresh(time.Unix(tc.Now, 0), time.Unix(tc.Previous, 0), time.Unix(tc.Expires, 0))
		if got.Unix() != tc.Next {
			t.Errorf("%s: got %v, want %d", tc.Name, got.Unix(), tc.Next)
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	c := &Controller{remote: &remoteConnection{ctx: ctx, site: "site"}, status: Status{SiteID: "site", Lease: model.Lease{ID: "lease"}}}
	for _, tc := range fixture.States {
		c.status.State = tc.State
		got := c.Status()
		if got.RemoteActive != tc.Active || got.RemoteReady != tc.Ready {
			t.Errorf("%s: active=%t ready=%t", tc.State, got.RemoteActive, got.RemoteReady)
		}
	}
	for _, tc := range fixture.Paths {
		if remoteAllowed(tc.Method, tc.Path) != tc.Allow {
			t.Errorf("path contract: %s %s", tc.Method, tc.Path)
		}
	}
	c.status.State = "recovering"
	cancel()
	if c.Status().RemoteActive {
		t.Fatal("cancelled recovery retained remote context")
	}
}

func TestRefreshRetryAfter(t *testing.T) {
	now := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	for input, seconds := range map[string]int{"60": 60, "-1": 0, "invalid": 0, "Tue, 01 Dec 2026 00:01:00 GMT": 60} {
		if got := retryAfter(input, now); got != time.Duration(seconds)*time.Second {
			t.Errorf("%q: %v", input, got)
		}
	}
}
