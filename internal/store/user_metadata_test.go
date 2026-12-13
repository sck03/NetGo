package store

import (
	"errors"
	"netgo/internal/authorization"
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

func TestMetadataBatchReadsCurrentRows(t *testing.T) {
	s, c := renewalFixture(t)
	ctx := authorization.WithAdmin(t.Context(), c)
	if err := s.Update(func(st *model.State) error {
		u := st.Users[c.UserID]
		u.Role = "admin"
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	edit := func(id, name string) *pendingWrite {
		return &pendingWrite{ctx: ctx, apply: func(tx *writeBatch) error {
			load := func(tx *writeBatch) (model.State, error) { return tx.metadataState(ctx, id, c) }
			return applyUpdate(ctx, tx, load, func(st *model.State) error {
				if err := authorization.CheckAdmin(ctx, st); err != nil {
					return err
				}
				u, ok := st.Users[id]
				if !ok {
					return model.ErrNotFound
				}
				u.Name = name
				st.Users[id] = u
				st.Record(c.UserID, "user.update", id)
				return nil
			})
		}}
	}
	revoke := &pendingWrite{ctx: ctx, apply: func(tx *writeBatch) error {
		_, err := tx.ExecContext(ctx, "DELETE FROM credentials WHERE id=?", c.TokenHash)
		return err
	}}
	group := []*pendingWrite{edit("1", "first"), edit("missing", "absent"), edit(c.UserID, "self"),
		edit("1", "second"), revoke, edit("1", "revoked")}
	if err := s.commitGroup(group); err != nil {
		t.Fatal(err)
	}
	for i, want := range []error{nil, model.ErrNotFound, nil, nil, nil, model.ErrUnauthorized} {
		if w := group[i]; !errors.Is(w.err, want) || w.panicValue != nil {
			t.Fatalf("member %d: error %v, panic %v, want %v", i, w.err, w.panicValue, want)
		}
	}
	st, err := s.View()
	if err != nil || st.Users["1"].Name != "second" || st.Users["1"].EditRevision != 2 || st.Users[c.UserID].Name != "self" {
		t.Fatal("unexpected names or revision after batch", err)
	}
	var count int
	if err := s.db.QueryRow("SELECT count(*) FROM audit_events").Scan(&count); err != nil || count != 3 {
		t.Fatal("unexpected audit count", count, err)
	}
}
