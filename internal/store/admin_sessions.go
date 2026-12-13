package store

import (
	"context"
	"encoding/json"
	"netgo/internal/model"
	"time"
)

// Keep device and lease pagination independent. The UI only needs the owner
// label and cleanup state, not a copy of each user or the device's peer keys.
type AdminDeviceRow struct {
	model.CleanupRetry
	ID            string    `json:"id"`
	Owner         string    `json:"owner"`
	IP            string    `json:"ip"`
	CreatedAt     time.Time `json:"created_at"`
	DeletePending bool      `json:"delete_pending"`
}

type AdminDevicePage struct {
	Devices   []AdminDeviceRow `json:"devices"`
	NextAfter string           `json:"next_after"`
}

func (s *Store) AdminDevices(ctx context.Context, after string) (AdminDevicePage, error) {
	page := AdminDevicePage{Devices: []AdminDeviceRow{}}
	rows, err := s.reader.QueryContext(ctx, `SELECT d.id,d.data,coalesce(nullif(json_extract(u.data,'$.alias'),''),d.user_id)
		FROM devices d JOIN users u ON u.id=d.user_id
		WHERE d.id>? AND coalesce(json_extract(d.data,'$.client_type'),'')<>'admin'
		ORDER BY d.id LIMIT ?`, after, adminPageSize+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		if len(page.Devices) == adminPageSize {
			page.NextAfter = page.Devices[adminPageSize-1].ID
			break
		}
		var id, owner string
		var data []byte
		if err = rows.Scan(&id, &data, &owner); err != nil {
			return page, err
		}
		var row AdminDeviceRow
		if err = json.Unmarshal(data, &row); err != nil {
			return page, err
		}
		row.ID, row.Owner = id, owner
		page.Devices = append(page.Devices, row)
	}
	return page, rows.Err()
}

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
	page := AdminSessionPage{Sessions: []AdminSessionRow{}}
	stamp := now.UTC().Format(time.RFC3339Nano)
	rows, err := s.reader.QueryContext(ctx, `SELECT l.id,l.device_id,
	 coalesce(nullif(json_extract(u.data,'$.alias'),''),l.user_id),json_extract(l.data,'$.ip'),json_extract(l.data,'$.expires_at')
	 FROM vpn_leases l JOIN users u ON u.id=l.user_id WHERE l.id>? AND `+activeLeaseFilter+` ORDER BY l.id LIMIT ?`, after, stamp, stamp, adminPageSize+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		if len(page.Sessions) == adminPageSize {
			page.NextAfter = page.Sessions[adminPageSize-1].ID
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
