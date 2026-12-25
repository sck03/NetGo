package store

import (
	"context"
	"fmt"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"testing"
	"time"
)

func BenchmarkReadPaths(b *testing.B) {
	db, e := Open(":memory:")
	if e != nil {
		b.Fatal(e)
	}
	defer db.Close()
	e = db.Update(func(st *model.State) error {
		for i := 0; i < 200; i++ {
			id := fmt.Sprint(i)
			st.Users[id] = model.User{ID: id, Alias: "user" + id, Resources: []string{"r"}}
			st.Devices[id] = model.Device{ID: id, UserID: id}
			st.Credentials[id] = model.Credential{UserID: id, DeviceID: id, ExpiresAt: time.Now().Add(time.Hour)}
		}
		st.Resources["r"] = model.Resource{ID: "r", Ports: []uint16{443}}
		for i := 0; i < 10000; i++ {
			st.Record("admin", "seed", "test")
		}
		return nil
	})
	if e != nil {
		b.Fatal(e)
	}
	b.Run("DomainSnapshot", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			if _, e := db.View(); e != nil {
				b.Fatal(e)
			}
		}
	})
	b.Run("AdminSummary", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			if _, _, e := db.AdminSummary(context.Background(), time.Now()); e != nil {
				b.Fatal(e)
			}
		}
	})
	b.Run("IndexedIdentity", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			if _, _, _, e := db.Identity(context.Background(), "100"); e != nil {
				b.Fatal(e)
			}
		}
	})
	b.Run("AuditPage100", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			if _, e := db.Audit(context.Background(), 0, 100); e != nil {
				b.Fatal(e)
			}
		}
	})
}

func BenchmarkVPNMutationScopes(b *testing.B) {
	db, credential := renewalFixture(b)
	ctx := context.Background()
	for _, run := range []struct {
		name  string
		write func(context.Context, func(*model.State) error) error
	}{
		{"FullReplaySet", db.VPNUpdate},
		{"Sweep", func(ctx context.Context, fn func(*model.State) error) error {
			return db.VPNSweep(ctx, time.Now(), fn)
		}},
		{"AccessMutation", db.VPNAccessUpdate},
		{"LeaseRevocation", func(ctx context.Context, fn func(*model.State) error) error {
			return db.VPNLeaseUpdate(ctx, credential, fn)
		}},
		{"ResourceEdit", func(ctx context.Context, fn func(*model.State) error) error {
			return db.VPNResourceUpdate(ctx, credential, "2", ResourceEdit, fn)
		}},
		{"PermissionEdit", func(ctx context.Context, fn func(*model.State) error) error {
			return db.VPNUserEdit(ctx, credential, "2", []string{"2"}, fn)
		}},
		{"SingleAdmissionKey", func(ctx context.Context, fn func(*model.State) error) error {
			return db.VPNAdmission(ctx, credential, "0", fn)
		}},
	} {
		b.Run(run.name, func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				if err := run.write(ctx, func(*model.State) error { return nil }); err != nil {
					b.Fatal(err)
				}
			}
		})
	}
	b.Run("AccountMetadata", func(b *testing.B) {
		db, credential := metadataFixture(b)
		ctx := authorization.WithAdmin(ctx, credential)
		b.ReportAllocs()
		for b.Loop() {
			if _, err := db.UserMetadataUpdate(ctx, "1", "", func(model.User) error { return nil }); err != nil {
				b.Fatal(err)
			}
		}
	})
}
