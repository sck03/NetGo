package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"netgo/internal/model"
	"time"
)

// Only a genuinely idle host can use the narrow write. An issued or active
// ticket must be checked against LastSeen *before* that value advances.
const idleHostSQL = `SELECT d.data,u.data,c.data,h.data FROM (SELECT 1)
 LEFT JOIN devices d ON d.id=?1 LEFT JOIN users u ON u.id=?2
 LEFT JOIN credentials c ON c.id=?3 LEFT JOIN hosts h ON h.id=?1
 WHERE NOT EXISTS (SELECT 1 FROM remote_sessions WHERE state IN ('issued','active') AND host_id=?1)`

// RemoteIdleHeartbeat shares the durable commit with concurrent short writes.
// The callback may only propose a timestamp. False requests a full transaction.
func (s *Store) RemoteIdleHeartbeat(ctx context.Context, c model.Credential, validate func(*model.State) (time.Time, error)) (bool, error) {
	idle := false
	err := s.groupWrite(ctx, func(tx *writeBatch) error {
		if err := tx.ensureWriterLock(ctx); err != nil {
			return err
		}
		var d, u, auth, h []byte
		err := tx.QueryRowContext(ctx, idleHostSQL, c.DeviceID, c.UserID, c.TokenHash).Scan(&d, &u, &auth, &h)
		if err == sql.ErrNoRows {
			return nil
		}
		if err != nil {
			return err
		}
		idle = true
		// The callback only authenticates this device and its current VPN lease.
		st := model.State{
			Schema: model.Schema, Devices: make(map[string]model.Device, 1),
			Users: make(map[string]model.User, 1), Credentials: make(map[string]model.Credential, 1),
			Hosts: make(map[string]model.Host, 1), Leases: make(map[string]model.Lease, 1),
		}
		if err = decodeRow(st.Devices, c.DeviceID, d); err != nil {
			return err
		}
		if err = decodeRow(st.Users, c.UserID, u); err != nil {
			return err
		}
		if err = decodeRow(st.Credentials, c.TokenHash, auth); err != nil {
			return err
		}
		if err = decodeRow(st.Hosts, c.DeviceID, h); err != nil {
			return err
		}
		if err = readRowsContext(ctx, tx.Tx, "vpn_leases", st.Leases, "WHERE device_id=?", c.DeviceID); err != nil {
			return err
		}
		host := st.Hosts[c.DeviceID]
		now, err := validate(&st)
		if err != nil {
			return err
		}
		// Coalesce sub-second duplicates only. Normal scheduled beats always persist.
		if elapsed := now.Sub(host.LastSeen); elapsed >= 0 && elapsed < time.Second {
			return nil
		}
		host.LastSeen = now
		raw, err := json.Marshal(host)
		if err != nil {
			return err
		}
		_, err = tx.ExecContext(ctx, "UPDATE hosts SET data=? WHERE id=?", string(raw), c.DeviceID)
		return err
	})
	return idle, err
}
