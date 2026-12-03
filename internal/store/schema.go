package store

import (
	"netgo/internal/model"
	"strconv"
)

// Indexed generated columns keep one canonical representation per entity while
// SQLite enforces ownership, uniqueness and referential integrity. Deferred
// foreign keys allow an entire user/device revocation in a single transaction.
var schema = []string{
	`CREATE TABLE metadata(id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL, observed_revision INTEGER NOT NULL, last_error TEXT NOT NULL, nonce_count INTEGER NOT NULL DEFAULT 0, nonce_sweep_ms INTEGER NOT NULL DEFAULT 0)`,
	`INSERT INTO metadata(id,revision,observed_revision,last_error) VALUES(1,0,0,'')`,
	`CREATE TABLE users(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), alias TEXT GENERATED ALWAYS AS(nullif(lower(json_extract(data,'$.alias')),'')) VIRTUAL UNIQUE)`,
	`CREATE TABLE resources(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)))`,
	`CREATE INDEX user_email ON users(lower(json_extract(data,'$.email')))`,
	`CREATE TABLE devices(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), user_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.user_id')) VIRTUAL NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED)`,
	`CREATE INDEX devices_user ON devices(user_id)`,
	`CREATE TABLE vpn_leases(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), user_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.user_id')) VIRTUAL NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED, device_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.device_id')) VIRTUAL NOT NULL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED)`,
	`CREATE INDEX vpn_leases_device ON vpn_leases(device_id)`,
	`CREATE TABLE credentials(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), user_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.user_id')) VIRTUAL NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED, device_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.device_id')) VIRTUAL NOT NULL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED)`,
	`CREATE INDEX credentials_device ON credentials(device_id)`,
	`CREATE UNIQUE INDEX credential_recovery ON credentials(json_extract(data,'$.refresh.previous_hash')) WHERE json_extract(data,'$.refresh.previous_hash') IS NOT NULL`,
	`CREATE INDEX credentials_expiry ON credentials(julianday(json_extract(data,'$.expires_at')))`,
	`CREATE INDEX vpn_lease_expiry ON vpn_leases(julianday(json_extract(data,'$.expires_at')))`,
	`CREATE INDEX admin_devices ON devices(id) WHERE json_extract(data,'$.client_type')='admin'`,
	`CREATE TABLE operation_keys(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)))`,
	`CREATE INDEX operation_expiry ON operation_keys(julianday(json_extract(data,'$.expires_at')))`,
	`CREATE TABLE account_cleanups(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)))`,
	`CREATE UNIQUE INDEX account_cleanup_email ON account_cleanups(lower(json_extract(data,'$.email'))) WHERE json_extract(data,'$.email')!=''`,
	`CREATE UNIQUE INDEX account_cleanup_alias ON account_cleanups(lower(json_extract(data,'$.alias'))) WHERE json_extract(data,'$.alias')!=''`,
	`CREATE INDEX account_cleanup_due ON account_cleanups(julianday(json_extract(data,'$.cleanup_after')),id)`,
	`CREATE TABLE hosts(id TEXT PRIMARY KEY NOT NULL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED, data TEXT NOT NULL CHECK(json_valid(data)), revision INTEGER GENERATED ALWAYS AS(json_extract(data,'$.revision')) VIRTUAL NOT NULL CHECK(revision>0))`,
	`CREATE TABLE remote_grants(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), user_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.user_id')) VIRTUAL NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED, host_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.host_id')) VIRTUAL NOT NULL REFERENCES hosts(id) DEFERRABLE INITIALLY DEFERRED, UNIQUE(user_id,host_id))`,
	`CREATE INDEX remote_grants_host ON remote_grants(host_id,id)`,
	`CREATE TABLE remote_sessions(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)), user_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.user_id')) VIRTUAL NOT NULL, host_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.host_id')) VIRTUAL NOT NULL, controller_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.controller_id')) VIRTUAL NOT NULL, state TEXT GENERATED ALWAYS AS(json_extract(data,'$.state')) VIRTUAL NOT NULL CHECK(state IN ('issued','active','closed')),
	 live_user TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN user_id END) VIRTUAL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
	 live_host TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN host_id END) VIRTUAL REFERENCES hosts(id) DEFERRABLE INITIALLY DEFERRED,
	 live_controller TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN controller_id END) VIRTUAL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED)`,
	`CREATE UNIQUE INDEX remote_host_active ON remote_sessions(host_id) WHERE state IN ('issued','active')`,
	`CREATE INDEX remote_controller ON remote_sessions(controller_id,state)`,
	`CREATE INDEX remote_generation ON remote_sessions(controller_id,json_extract(data,'$.generation') DESC)`,
	`CREATE INDEX remote_user_active ON remote_sessions(user_id) WHERE state IN ('issued','active')`,
	`CREATE INDEX remote_history_time ON remote_sessions(julianday(json_extract(data,'$.created_at')),id) WHERE state='closed'`,
	`CREATE INDEX remote_history_expiry ON remote_sessions(julianday(json_extract(data,'$.closed_at')),id) WHERE state='closed'`,
	`CREATE TABLE remote_operations(id TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)))`,
	`CREATE INDEX remote_operation_expiry ON remote_operations(julianday(json_extract(data,'$.expires_at')))`,
	`CREATE TABLE ticket_nonces(id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=64), expires_ms INTEGER NOT NULL)`,
	`CREATE INDEX nonce_expiry ON ticket_nonces(expires_ms)`,
	`CREATE TRIGGER nonce_insert AFTER INSERT ON ticket_nonces BEGIN UPDATE metadata SET nonce_count=nonce_count+1 WHERE id=1; END`,
	`CREATE TRIGGER nonce_delete AFTER DELETE ON ticket_nonces BEGIN UPDATE metadata SET nonce_count=nonce_count-1 WHERE id=1; END`,
	`CREATE TABLE audit_events(sequence INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL CHECK(json_valid(data)))`,
	`PRAGMA application_id=` + strconv.Itoa(applicationID),
	`PRAGMA user_version=` + strconv.Itoa(model.Schema),
}
