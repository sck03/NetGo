package store

import (
	"context"
	"encoding/json"
	"netgo/internal/model"
	"time"
)

// AccountCleanup reserves a creation before upstream IO and owns its compensation
// until publication. It never stores credentials or an initial password.
type AccountCleanup struct {
	ID          string    `json:"id"`
	Alias       string    `json:"alias"`
	Email       string    `json:"email"`
	Name        string    `json:"name"`
	Pending     bool      `json:"pending"`
	CreatedAt   time.Time `json:"created_at"`
	LastChecked time.Time `json:"last_checked"`
	Status      string    `json:"status"`
	model.CleanupRetry
}

// CanManage uses server time for both the operator DTO and final authorization.
func (item AccountCleanup) CanManage(now time.Time) bool {
	return !item.Pending || !item.CreatedAt.IsZero() && now.Sub(item.CreatedAt) >= 10*time.Minute
}

// ReserveAccountCreation precedes the upstream POST. Alias and email reservations
// survive restarts and fence other processes using this database as well.
func (s *Store) ReserveAccountCreation(ctx context.Context, item AccountCleanup) error {
	if item.CreatedAt.IsZero() {
		item.CreatedAt = time.Now().UTC()
	}
	b, err := json.Marshal(item)
	if err != nil {
		return err
	}
	result, err := s.db.ExecContext(ctx, `INSERT OR IGNORE INTO account_cleanups(id,data)
	 SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM users WHERE id=?1 OR (?3!='' AND lower(json_extract(data,'$.alias'))=lower(?3))
	 OR (?4!='' AND lower(json_extract(data,'$.email'))=lower(?4)))`, item.ID, string(b), item.Alias, item.Email)
	if err != nil {
		return err
	}
	n, err := result.RowsAffected()
	if err == nil && n == 0 {
		return model.ErrAccountConflict
	}
	return err
}

// ResolveAccountCreation retains the reservation until local publication or
// compensation completes. A failed write leaves the email intent recoverable.
func (s *Store) ResolveAccountCreation(item AccountCleanup, id string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	previous := item.ID
	item.ID, item.Pending = id, false
	b, err := json.Marshal(item)
	if err != nil {
		return err
	}
	result, err := s.db.ExecContext(ctx, `UPDATE OR IGNORE account_cleanups SET id=?,data=? WHERE id=?`, id, string(b), previous)
	if err != nil {
		return err
	}
	n, err := result.RowsAffected()
	if err == nil && n != 1 {
		return model.ErrAccountConflict
	}
	return err
}

func (s *Store) PendingAccountCleanups(ctx context.Context, now time.Time, limit int) ([]AccountCleanup, error) {
	if limit < 1 || limit > 100 {
		limit = 16
	}
	rows, err := s.reader.QueryContext(ctx, `SELECT data FROM account_cleanups
	 WHERE julianday(json_extract(data,'$.cleanup_after'))<=julianday(?)
	 ORDER BY julianday(json_extract(data,'$.cleanup_after')),id LIMIT ?`, now.UTC().Format(time.RFC3339Nano), limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	items := []AccountCleanup{}
	for rows.Next() {
		var raw []byte
		var item AccountCleanup
		if err = rows.Scan(&raw); err != nil {
			return nil, err
		}
		if err = json.Unmarshal(raw, &item); err != nil {
			return nil, err
		}
		items = append(items, item)
	}
	return items, rows.Err()
}

func (s *Store) AccountCleanup(ctx context.Context, id string) (AccountCleanup, error) {
	return entity[AccountCleanup](ctx, s, "account_cleanups", id)
}

// Compensation survives cancellation of the originating request, but never
// waits indefinitely for the writer pool.
func (s *Store) FinishAccountCleanup(id string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_, err := s.db.ExecContext(ctx, "DELETE FROM account_cleanups WHERE id=?", id)
	return err
}

func (s *Store) DeferAccountCleanup(item AccountCleanup, now time.Time) error {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	item.Failed(now)
	b, err := json.Marshal(item)
	if err != nil {
		return err
	}
	_, err = s.db.ExecContext(ctx, "UPDATE account_cleanups SET data=? WHERE id=?", string(b), item.ID)
	return err
}
