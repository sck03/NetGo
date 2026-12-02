package store

import (
	"context"
	"time"
)

type AdminSessionRow struct {
	ID        string `json:"id"`
	DeviceID  string `json:"device_id"`
	Owner     string `json:"owner"`
	IP        string `json:"ip"`
	ExpiresAt string `json:"expires_at"`
}

type AdminSessionPage struct {
	Sessions  []AdminSessionRow `json:"sessions"`
	NextAfter string            `json:"next_after"`
}

// A single indexed page supplies the display label and the device revocation key.
func (s *Store) AdminSessions(ctx context.Context, after string, now time.Time) (AdminSessionPage, error) {
	const limit = 50
	page := AdminSessionPage{Sessions: []AdminSessionRow{}}
	stamp := now.UTC().Format(time.RFC3339Nano)
	rows, err := s.reader.QueryContext(ctx, `SELECT l.id,l.device_id,
	 coalesce(nullif(json_extract(u.data,'$.alias'),''),l.user_id),json_extract(l.data,'$.ip'),json_extract(l.data,'$.expires_at')
	 FROM vpn_leases l JOIN users u ON u.id=l.user_id WHERE l.id>? AND `+activeLeaseFilter+` ORDER BY l.id LIMIT ?`, after, stamp, stamp, limit+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		if len(page.Sessions) == limit {
			page.NextAfter = page.Sessions[limit-1].ID
			break
		}
		var row AdminSessionRow
		if err := rows.Scan(&row.ID, &row.DeviceID, &row.Owner, &row.IP, &row.ExpiresAt); err != nil {
			return page, err
		}
		page.Sessions = append(page.Sessions, row)
	}
	return page, rows.Err()
}
