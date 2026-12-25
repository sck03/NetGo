package store

import (
	"context"
	"fmt"
	"netgo/internal/model"
	"testing"
	"time"
)

func TestAdminInventoryAndGrantPagesAreBounded(t *testing.T) {
	db, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	c := model.Credential{TokenHash: "admin", UserID: "admin", DeviceID: "browser", ExpiresAt: time.Now().Add(time.Hour)}
	err = db.Update(func(st *model.State) error {
		st.Users["admin"] = model.User{ID: "admin", Role: "admin"}
		st.Devices["browser"] = model.Device{ID: "browser", UserID: "admin"}
		st.Credentials[c.TokenHash] = c
		st.Devices["host"] = model.Device{ID: "host", UserID: "admin"}
		st.Hosts["host"] = model.Host{ID: "host", Name: "Host", Revision: 1}
		for i := 0; i < 1000; i++ {
			id := fmt.Sprintf("u%04d", i)
			st.Users[id] = model.User{ID: id, Alias: id}
			g := model.Hash(id + ":host")
			st.RemoteGrants[g] = model.RemoteGrant{ID: g, UserID: id, HostID: "host", EditToken: id}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	st, _, err := db.AdminRemotePage(context.Background(), c, "", "")
	if err != nil || len(st.RemoteGrants) != 0 || len(st.Users) != 1 {
		t.Fatal("inventory expanded grants", len(st.Users), err)
	}
	seen := map[string]bool{}
	after := ""
	for {
		page, err := db.AdminGrantPage(context.Background(), c, "host", "", after)
		if err != nil {
			t.Fatal(err)
		}
		if len(page.Grants) > 50 || len(page.Users) != len(page.Grants) || len(page.Caller.Users) != 1 || len(page.Caller.Devices) != 1 {
			t.Fatal("unbounded page")
		}
		for _, grant := range page.Grants {
			if seen[grant.ID] || grant.ID <= after || page.Users[grant.UserID] != grant.UserID {
				t.Fatal("duplicate, unordered or mismatched grant", grant.ID)
			}
			seen[grant.ID] = true
			after = grant.ID
		}
		if page.NextAfter == "" {
			break
		}
		if page.NextAfter != after {
			t.Fatal("cursor does not match final row")
		}
	}
	if len(seen) != 1000 {
		t.Fatal("missing grants", len(seen))
	}
	selected, err := db.AdminGrantPage(context.Background(), c, "host", "u0999", "")
	if err != nil || len(selected.Grants) != 1 || selected.Grants[0].EditToken != "u0999" {
		t.Fatal("off-page edit token missing", err)
	}
}
