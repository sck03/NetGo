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
