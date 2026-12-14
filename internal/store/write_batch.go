package store

import (
	"context"
	"database/sql"
)

type sqlWriter interface {
	ExecContext(context.Context, string, ...any) (sql.Result, error)
}

// Only the writer goroutine uses this batch. Statements belong to the
// transaction and database/sql closes them on commit or rollback. Cache
// compiled SQL only, never rows or authorization decisions.
type writeBatch struct {
	*sql.Tx
	statements map[string]*sql.Stmt
	locked     bool
}

// A SQLite write lock belongs to the outer transaction, including when a
// request rolls back to its savepoint. A failed lock attempt must be retried.
func (b *writeBatch) ensureWriterLock(ctx context.Context) error {
	if b.locked {
		return nil
	}
	err := lockWriter(ctx, b)
	b.locked = err == nil
	return err
}

func (b *writeBatch) prepare(ctx context.Context, query string) (*sql.Stmt, error) {
	if stmt := b.statements[query]; stmt != nil {
		return stmt, nil
	}
	stmt, err := b.PrepareContext(ctx, query)
	if err == nil && b.statements != nil {
		b.statements[query] = stmt
	}
	return stmt, err
}

func (b *writeBatch) ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error) {
	if b.statements == nil {
		return b.Tx.ExecContext(ctx, query, args...)
	}
	stmt, err := b.prepare(ctx, query)
	if err != nil {
		return nil, err
	}
	return stmt.ExecContext(ctx, args...)
}
