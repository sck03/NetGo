package store

import (
	"errors"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"path/filepath"
	"strings"
	"testing"
)

func metadataFixture(t testing.TB) (*Store, model.Credential) {
	t.Helper()
	db, c := renewalFixture(t)
	if err := db.Update(func(st *model.State) error {
		u := st.Users[c.UserID]
		u.Role = "admin"
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	return db, c
}

func TestUserMetadataScopePreservesUnrelatedAuthorization(t *testing.T) {
	db, credential := metadataFixture(t)
	ctx := authorization.WithAdmin(t.Context(), credential)
	before, err := db.View()
	if err != nil {
		t.Fatal(err)
	}
	saved, err := db.UserMetadataUpdate(ctx, "1", "New display name", func(u model.User) error {
		u.Role, u.Resources[0], u.AuthRevision = "admin", "0", 9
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
	if !u.Equal(saved) || !before.Equal(after) {
		t.Fatal("display edit changed unrelated state")
	}
	page, err := db.Audit(ctx, 0, 10)
	if err != nil || len(page.Events) != 1 || page.Events[0].Action != "user.update" || page.Events[0].Actor != credential.UserID || page.Events[0].Object != u.ID {
		t.Fatal("incorrect audit after display edit", page, err)
	}
}

func TestMetadataBatchReadsCurrentRows(t *testing.T) {
	s, c := metadataFixture(t)
	ctx := authorization.WithAdmin(t.Context(), c)
	if _, err := s.db.Exec(`CREATE TRIGGER reject_audit BEFORE INSERT ON audit_events
		WHEN json_extract(NEW.data,'$.object')='2' BEGIN SELECT raise(ABORT,'audit unavailable'); END`); err != nil {
		t.Fatal(err)
	}
	edit := func(id, name string) *pendingWrite {
		return &pendingWrite{ctx: ctx, apply: func(tx *writeBatch) error {
			_, err := tx.renameUser(ctx, id, name, func(model.User) error { return nil })
			return err
		}}
	}
	revoke := &pendingWrite{ctx: ctx, apply: func(tx *writeBatch) error {
		_, err := tx.ExecContext(ctx, "DELETE FROM credentials WHERE id=?", c.TokenHash)
		return err
	}}
	failedAudit := edit("2", "must roll back")
	missing, revoked := edit("missing", "absent"), edit("1", "revoked")
	group := []*pendingWrite{edit("1", "first"), missing, edit(c.UserID, "self"),
		failedAudit, edit("1", "second"), edit("1", "second"), revoke, revoked}
	if err := s.commitGroup(group); err != nil {
		t.Fatal(err)
	}
	wantErrors := map[*pendingWrite]error{missing: model.ErrNotFound, revoked: model.ErrUnauthorized}
	for i, w := range group {
		if w.panicValue != nil {
			t.Fatalf("member %d panicked: %v", i, w.panicValue)
		}
		if w == failedAudit {
			if w.err == nil || !strings.Contains(w.err.Error(), "audit unavailable") {
				t.Fatal("expected audit failure", w.err)
			}
		} else if want := wantErrors[w]; !errors.Is(w.err, want) {
			t.Fatalf("member %d: error %v, want %v", i, w.err, want)
		}
	}
	st, err := s.View()
	if err != nil || st.Users["1"].Name != "second" || st.Users["1"].EditRevision != 2 || st.Users[c.UserID].Name != "self" ||
		st.Users["2"].Name != "" || st.Users["2"].EditRevision != 0 {
		t.Fatal("unexpected names or revision after batch", err)
	}
	var count int
	if err := s.db.QueryRow("SELECT count(*) FROM audit_events").Scan(&count); err != nil || count != 3 {
		t.Fatal("unexpected audit count", count, err)
	}
}

func TestMetadataWriterFenceAndNoOp(t *testing.T) {
	ctx := t.Context()
	path := filepath.Join(t.TempDir(), "metadata.db")
	db, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	u := model.User{ID: "u", Name: "name", EditRevision: ^uint64(0)}
	if err := db.Update(func(st *model.State) error { st.Users[u.ID] = u; return nil }); err != nil {
		t.Fatal(err)
	}
	other, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer other.Close()
	if _, err := other.db.Exec("PRAGMA busy_timeout=0"); err != nil {
		t.Fatal(err)
	}
	changes := func() int {
		var n int
		if err := db.db.QueryRow("SELECT total_changes()").Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	before := changes()
	checked := false
	checkFence := func(model.User) error {
		checked = true
		_, err := other.db.Exec("UPDATE metadata SET revision=revision+1 WHERE id=1")
		if err == nil || !strings.Contains(err.Error(), "SQLITE_BUSY") {
			return errors.New("second writer was not fenced")
		}
		return nil
	}
	saved, err := db.UserMetadataUpdate(ctx, u.ID, u.Name, checkFence)
	if err != nil || !checked || !saved.Equal(u) || changes() != before {
		t.Fatal("no-op must validate under the writer lock without changing rows", err)
	}
	// Roll back the first member after acquiring the lock. The second must
	// still exclude a different connection while validating its current row.
	checked = false
	edit := func(id string) *pendingWrite {
		return &pendingWrite{ctx: ctx, apply: func(b *writeBatch) error {
			_, err := b.renameUser(ctx, id, u.Name, checkFence)
			return err
		}}
	}
	missing, same := edit("missing"), edit(u.ID)
	if err := db.commitGroup([]*pendingWrite{missing, same}); err != nil {
		t.Fatal(err)
	}
	if !errors.Is(missing.err, model.ErrNotFound) || same.err != nil || same.panicValue != nil || !checked || changes() != before {
		t.Fatal("writer fence after savepoint rollback", missing.err, same.err, same.panicValue)
	}
	_, err = db.UserMetadataUpdate(ctx, u.ID, "overflow", func(model.User) error { return nil })
	if !errors.Is(err, model.ErrEditConflict) || changes() != before {
		t.Fatal("edit revision overflow", err)
	}
}
