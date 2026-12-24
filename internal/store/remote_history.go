package store

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"netgo/internal/model"
	"time"
)

type HistorySession struct {
	Capabilities uint32    `json:"capabilities"`
	ID           string    `json:"id"`
	UserID       string    `json:"user_id"`
	ControllerID string    `json:"controller_id"`
	HostID       string    `json:"host_id"`
	CloseReason  string    `json:"close_reason"`
	CreatedAt    time.Time `json:"created_at"`
	ActivatedAt  time.Time `json:"activated_at"`
	ClosedAt     time.Time `json:"closed_at"`
}

type RemoteHistory struct {
	Sessions   []HistorySession  `json:"sessions"`
	NextBefore string            `json:"next_before"`
	Users      map[string]string `json:"users"`
	Hosts      map[string]string `json:"hosts"`
}

func historyCutoff(now time.Time) string {
	return now.Add(-model.RemoteHistoryRetention).UTC().Format(time.RFC3339Nano)
}

func (s *Store) RemoteCleanupDue(ctx context.Context, now time.Time) (bool, error) {
	var due bool
	err := s.reader.QueryRowContext(ctx, `SELECT EXISTS(SELECT 1 FROM remote_sessions WHERE state IN ('issued','active')) OR
	 EXISTS(SELECT 1 FROM remote_sessions WHERE state='closed' AND julianday(json_extract(data,'$.closed_at')) < julianday(?2)) OR
	 EXISTS(SELECT 1 FROM remote_operations WHERE julianday(json_extract(data,'$.expires_at')) <= julianday(?1))`, now.UTC().Format(time.RFC3339Nano), historyCutoff(now)).Scan(&due)
	return due, err
}

type historyCursor struct {
	At time.Time `json:"at"`
	ID string    `json:"id"`
}

const historySQL = `SELECT r.data,coalesce(json_extract(u.data,'$.alias'),''),coalesce(json_extract(h.data,'$.name'),'')
     FROM remote_sessions r INDEXED BY remote_history_time LEFT JOIN users u ON u.id=r.user_id LEFT JOIN hosts h ON h.id=r.host_id
     WHERE r.state='closed' AND julianday(json_extract(r.data,'$.closed_at'))>=julianday(?1)`

// SQLite needs a scalar bound to seek the expression index before breaking ties.
const historySeek = ` AND julianday(json_extract(r.data,'$.created_at')) <= julianday(?2)
          AND (julianday(json_extract(r.data,'$.created_at')),r.id) < (julianday(?2),?3)`
const historyOrder = ` ORDER BY julianday(json_extract(r.data,'$.created_at')) DESC,r.id DESC LIMIT ?`

// The cursor includes the immutable creation time, so expiry or removal of the
// last row on a page cannot invalidate the following page. IDs break time ties.
func (s *Store) RemoteHistory(ctx context.Context, before string, limit int, now time.Time) (RemoteHistory, error) {
	if limit < 1 || limit > 100 {
		limit = 100
	}
	page := RemoteHistory{Sessions: []HistorySession{}, Users: map[string]string{}, Hosts: map[string]string{}}
	var cursor historyCursor
	if len(before) > 512 {
		return page, errors.New("invalid_remote_history_cursor")
	}
	if before != "" {
		raw, err := base64.RawURLEncoding.Strict().DecodeString(before)
		if err != nil || json.Unmarshal(raw, &cursor) != nil || cursor.At.IsZero() || cursor.ID == "" {
			return page, errors.New("invalid_remote_history_cursor")
		}
	}
	query := historySQL
	args := []any{historyCutoff(now)}
	if before != "" {
		query += historySeek
		args = append(args, cursor.At.UTC().Format(time.RFC3339Nano), cursor.ID)
	}
	query += historyOrder
	args = append(args, limit+1)
	rows, err := s.reader.QueryContext(ctx, query, args...)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		var raw []byte
		var session HistorySession
		var user, host string
		if err = rows.Scan(&raw, &user, &host); err != nil {
			return page, err
		}
		if err = json.Unmarshal(raw, &session); err != nil {
			return page, err
		}
		if len(page.Sessions) == limit {
			last := page.Sessions[limit-1]
			raw, _ := json.Marshal(historyCursor{At: last.CreatedAt, ID: last.ID})
			page.NextBefore = base64.RawURLEncoding.EncodeToString(raw)
			break
		}
		page.Users[session.UserID] = user
		page.Hosts[session.HostID] = host
		page.Sessions = append(page.Sessions, session)
	}
	return page, rows.Err()
}
