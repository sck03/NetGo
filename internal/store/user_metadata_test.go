package store

import (
	"netgo/internal/model"
	"testing"
)

func TestUserMetadataScopePreservesUnrelatedAuthorization(t *testing.T) {
	db, credential := renewalFixture(t)
	before, err := db.View()
	if err != nil {
		t.Fatal(err)
	}
	err = db.UserMetadataUpdate(t.Context(), "1", credential, func(st *model.State) error {
		if len(st.Users) != 2 || len(st.Devices) != 1 || len(st.Credentials) != 1 || len(st.Resources) != 0 ||
			len(st.Leases) != 0 || len(st.RemoteSessions) != 0 || len(st.Hosts) != 0 || len(st.RemoteGrants) != 0 {
			t.Fatal("display edit loaded unrelated authority")
		}
		u := st.Users["1"]
		u.Name = "New display name"
		st.Users[u.ID] = u
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	after, err := db.View()
	if err != nil {
		t.Fatal(err)
	}
	u := before.Users["1"]
	u.Name, u.EditRevision = "New display name", u.EditRevision+1
	before.Users[u.ID] = u
	if !before.Equal(after) {
		t.Fatal("display edit changed unrelated state")
	}
}
