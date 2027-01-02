//! SQLite adapter and transaction port. Business services never receive SQL handles.
mod query;
use netgo_domain::{AuditEntry, Error, Result, SCHEMA};
pub use query::{REMOTE_CHECK_BATCH, RemoteScope, Selection, select};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    User,
    Resource,
    Device,
    Credential,
    Lease,
    Host,
    Grant,
    Remote,
    Operation,
    Peer,
}
impl Kind {
    fn table(self) -> &'static str {
        match self {
            Self::User => "users",
            Self::Resource => "resources",
            Self::Device => "devices",
            Self::Credential => "credentials",
            Self::Lease => "vpn_leases",
            Self::Host => "hosts",
            Self::Grant => "remote_grants",
            Self::Remote => "remote_sessions",
            Self::Operation => "operations",
            Self::Peer => "peers",
        }
    }
}

/// Each call is one snapshot or one atomic command, including audit and replay fences.
pub trait Repository: Send + Sync {
    fn run(
        &self,
        write: bool,
        action: &mut dyn FnMut(&mut dyn UnitOfWork) -> Result<()>,
    ) -> Result<()>;
}
pub trait UnitOfWork {
    fn select(&self, query: Selection<'_>) -> Result<Vec<Value>>;
    fn remote_count(&self) -> Result<u64>;
    /// Run in commit order after releasing the writer. No hook runs on rollback.
    fn after_commit(&mut self, hook: Box<dyn FnOnce() -> Result<()> + Send>);
    fn get(&self, kind: Kind, id: &str) -> Result<Option<Value>>;
    fn list(
        &self,
        kind: Kind,
        owner: Option<&str>,
        after: &str,
        limit: usize,
    ) -> Result<Vec<Value>>;
    fn put(&mut self, kind: Kind, id: &str, value: &Value) -> Result<()>;
    fn delete(&mut self, kind: Kind, id: &str) -> Result<()>;
    fn delete_owned(&mut self, kind: Kind, owner: &str) -> Result<()>;
    fn secret(&self, id: &str) -> Result<Option<Vec<u8>>>;
    fn save_secret(&mut self, id: &str, bytes: &[u8]) -> Result<()>;
    fn remove_secret(&mut self, id: &str) -> Result<()>;
    fn consume_nonce(&mut self, digest: &str, expires_ms: i64, now_ms: i64) -> Result<()>;
    fn audit(&mut self, actor: &str, action: &str, object: &str, at: &str) -> Result<()>;
    fn audit_page(&self, before: i64, limit: usize) -> Result<Vec<AuditEntry>>;
    fn revision(&mut self, advance: bool) -> Result<u64>;
    fn counts(&self) -> Result<BTreeMap<String, u64>>;
}
pub fn transaction<T>(
    repository: &dyn Repository,
    write: bool,
    action: impl FnOnce(&mut dyn UnitOfWork) -> Result<T>,
) -> Result<T> {
    let mut action = Some(action);
    let mut result = None;
    repository.run(write, &mut |unit| {
        result = Some(action
            .take()
            .ok_or(Error::Storage("transaction invoked twice".into()))?(
            unit
        )?);
        Ok(())
    })?;
    result.ok_or(Error::Storage("transaction was not invoked".into()))
}
pub fn get<T: DeserializeOwned>(unit: &dyn UnitOfWork, kind: Kind, id: &str) -> Result<T> {
    serde_json::from_value(unit.get(kind, id)?.ok_or(Error::NotFound)?).map_err(Into::into)
}
pub fn list<T: DeserializeOwned>(
    unit: &dyn UnitOfWork,
    kind: Kind,
    owner: Option<&str>,
    after: &str,
    limit: usize,
) -> Result<Vec<T>> {
    unit.list(kind, owner, after, limit)?
        .into_iter()
        .map(|v| serde_json::from_value(v).map_err(Into::into))
        .collect()
}
pub fn put<T: Serialize>(unit: &mut dyn UnitOfWork, kind: Kind, id: &str, value: &T) -> Result<()> {
    unit.put(kind, id, &serde_json::to_value(value)?)
}
pub struct Sqlite {
    connection: Mutex<Connection>,
    readers: [Mutex<Connection>; 2],
    next_reader: AtomicUsize,
    deliveries: Mutex<Option<mpsc::Receiver<()>>>,
}
fn sql_error(error: rusqlite::Error) -> Error {
    Error::Storage(error.to_string())
}
impl Sqlite {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path).map_err(sql_error)?;
        let version: u32 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(sql_error)?;
        let app_id: u32 = connection
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(sql_error)?;
        let tables: u32 = connection.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'", [], |row| row.get(0)).map_err(sql_error)?;
        if (tables != 0 && (version != SCHEMA || app_id != 0x4e475233))
            || (tables == 0 && (version != 0 || app_id != 0))
        {
            return Err(Error::Schema);
        }
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(sql_error)?;
        connection
            .execute_batch(
                "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
            )
            .map_err(sql_error)?;
        if tables == 0 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE metadata(id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL);
                INSERT INTO metadata VALUES(1,0);
                CREATE TABLE secrets(id TEXT PRIMARY KEY, value BLOB NOT NULL);
                CREATE TABLE nonces(id TEXT PRIMARY KEY, expires_ms INTEGER NOT NULL);
                CREATE INDEX nonce_expiry ON nonces(expires_ms);
                CREATE TABLE audit(sequence INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, object TEXT NOT NULL);").map_err(sql_error)?;
            for kind in [
                Kind::User,
                Kind::Resource,
                Kind::Device,
                Kind::Credential,
                Kind::Lease,
                Kind::Host,
                Kind::Grant,
                Kind::Remote,
                Kind::Operation,
                Kind::Peer,
            ] {
                let table = kind.table();
                let relations = match kind {
                    Kind::Device => {
                        ", FOREIGN KEY(owner) REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED"
                    }
                    Kind::Credential | Kind::Lease | Kind::Peer => {
                        ", device_id TEXT GENERATED ALWAYS AS(json_extract(data,'$.device_id')) VIRTUAL NOT NULL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED, FOREIGN KEY(owner) REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED"
                    }
                    Kind::Host => {
                        ", FOREIGN KEY(id) REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED"
                    }
                    Kind::Grant => {
                        ", FOREIGN KEY(owner) REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED, FOREIGN KEY(host) REFERENCES hosts(id) DEFERRABLE INITIALLY DEFERRED"
                    }
                    Kind::Remote => {
                        ", live_user TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN owner END) VIRTUAL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED, live_host TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN host END) VIRTUAL REFERENCES hosts(id) DEFERRABLE INITIALLY DEFERRED, live_controller TEXT GENERATED ALWAYS AS(CASE WHEN state!='closed' THEN json_extract(data,'$.controller_id') END) VIRTUAL REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED"
                    }
                    _ => "",
                };
                connection.execute_batch(&format!("CREATE TABLE {table}(id TEXT PRIMARY KEY, owner TEXT NOT NULL, host TEXT NOT NULL, state TEXT NOT NULL, expires_ms INTEGER NOT NULL, data TEXT NOT NULL CHECK(json_valid(data)){relations});")).map_err(sql_error)?;
            }
            connection.execute_batch(&format!("CREATE UNIQUE INDEX user_alias ON users(lower(json_extract(data,'$.alias')));
                CREATE UNIQUE INDEX user_email ON users(lower(json_extract(data,'$.email')));
                CREATE UNIQUE INDEX peer_wireguard_key ON peers(json_extract(data,'$.public_key'));
                CREATE UNIQUE INDEX grant_binding ON remote_grants(owner,host);
                CREATE UNIQUE INDEX remote_host_active ON remote_sessions(host) WHERE state!='closed';
                PRAGMA application_id=1313296947; PRAGMA user_version={SCHEMA}; COMMIT;")).map_err(sql_error)?;
        }
        connection
            .execute_batch(query::INDEXES)
            .map_err(sql_error)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        let reader = || -> Result<_> {
            let connection =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(sql_error)?;
            connection
                .busy_timeout(std::time::Duration::from_secs(5))
                .map_err(sql_error)?;
            Ok(Mutex::new(connection))
        };
        Ok(Self {
            readers: [reader()?, reader()?],
            next_reader: AtomicUsize::new(0),
            deliveries: Mutex::default(),
            connection: Mutex::new(connection),
        })
    }
    fn existing(path: &Path) -> Result<Connection> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(sql_error)?;
        let version: u32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(sql_error)?;
        let app_id: u32 = db
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(sql_error)?;
        if version != SCHEMA || app_id != 0x4e475233 {
            return Err(Error::Schema);
        }
        Ok(db)
    }

    /// Service startup must not create a new database after a failed install.
    pub fn has_users(path: &Path) -> Result<bool> {
        Self::existing(path)?
            .query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |row| row.get(0))
            .map_err(sql_error)
    }

    /// Inspect restored data without initializing or migrating an empty file.
    pub fn validate_snapshot(path: &Path) -> Result<()> {
        let db = Self::existing(path)?;
        db.query_row(
            "SELECT revision FROM metadata WHERE id=1 AND revision>=0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(sql_error)?;
        let check: String = db
            .pragma_query_value(None, "quick_check", |r| r.get(0))
            .map_err(sql_error)?;
        if check != "ok" {
            return Err(Error::Schema);
        }
        Ok(())
    }

    pub fn snapshot(&self, output: &Path) -> Result<()> {
        if output.exists() {
            return Err(Error::Invalid("backup_target_exists"));
        }
        let connection = self
            .connection
            .lock()
            .map_err(|_| Error::Storage("poisoned lock".into()))?;
        let mut destination = Connection::open(output).map_err(sql_error)?;
        let backup =
            rusqlite::backup::Backup::new(&connection, &mut destination).map_err(sql_error)?;
        backup
            .run_to_completion(64, std::time::Duration::from_millis(10), None)
            .map_err(sql_error)
    }
}
struct SqlUnit<'a> {
    connection: &'a Connection,
    hooks: Vec<Box<dyn FnOnce() -> Result<()> + Send>>,
}
impl Repository for Sqlite {
    fn run(
        &self,
        write: bool,
        action: &mut dyn FnMut(&mut dyn UnitOfWork) -> Result<()>,
    ) -> Result<()> {
        let mut connection = if write {
            &self.connection
        } else {
            &self.readers[self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len()]
        }
        .lock()
        .map_err(|_| Error::Storage("poisoned lock".into()))?;
        let transaction = connection
            .transaction_with_behavior(if write {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            })
            .map_err(sql_error)?;
        let mut unit = SqlUnit {
            connection: &transaction,
            hooks: vec![],
        };
        let action = action(&mut unit);
        let hooks = std::mem::take(&mut unit.hooks);
        drop(unit);
        action?;
        if !write && !hooks.is_empty() {
            return Err(Error::Storage(
                "read transaction cannot schedule work".into(),
            ));
        }
        transaction.commit().map_err(sql_error)?;
        if hooks.is_empty() {
            return Ok(());
        }
        // Link deliveries while the commit order is known. The sender's drop
        // unblocks the next writer even on an error or unwind.
        let (turn, next) = mpsc::channel();
        let previous = self
            .deliveries
            .lock()
            .map_err(|_| Error::Storage("delivery queue poisoned".into()))?
            .replace(next);
        drop(connection);
        if let Some(previous) = previous {
            let _ = previous.recv();
        }
        for hook in hooks {
            hook()?;
        }
        drop(turn);
        Ok(())
    }
}
impl UnitOfWork for SqlUnit<'_> {
    fn select(&self, query: Selection<'_>) -> Result<Vec<Value>> {
        query::run(self.connection, query)
    }
    fn remote_count(&self) -> Result<u64> {
        self.connection
            .query_row(
                "SELECT count(*) FROM remote_sessions WHERE state!='closed' AND expires_ms>?",
                [netgo_domain::now().timestamp_millis()],
                |row| row.get::<_, i64>(0),
            )
            .map_err(sql_error)?
            .try_into()
            .map_err(|_| Error::Storage("negative counter".into()))
    }
    fn after_commit(&mut self, hook: Box<dyn FnOnce() -> Result<()> + Send>) {
        self.hooks.push(hook);
    }
    fn get(&self, kind: Kind, id: &str) -> Result<Option<Value>> {
        let data: Option<String> = self
            .connection
            .prepare_cached(&format!("SELECT data FROM {} WHERE id=?", kind.table()))
            .map_err(sql_error)?
            .query_row([id], |row| row.get(0))
            .optional()
            .map_err(sql_error)?;
        data.map(|data| serde_json::from_str(&data).map_err(Into::into))
            .transpose()
    }
    fn list(
        &self,
        kind: Kind,
        owner: Option<&str>,
        after: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let limit = i64::try_from(limit).map_err(|_| Error::Invalid("invalid_page_limit"))?;
        let filter = if owner.is_some() { "AND owner=?3" } else { "" };
        let mut statement = self
            .connection
            .prepare_cached(&format!(
                "SELECT data FROM {} WHERE id>?1 {filter} ORDER BY id LIMIT ?2",
                kind.table()
            ))
            .map_err(sql_error)?;
        let args = if owner.is_some() {
            params![after, limit, owner]
        } else {
            params![after, limit]
        };
        let rows = statement
            .query_map(args, |row| row.get::<_, String>(0))
            .map_err(sql_error)?;
        rows.map(|row| Ok(serde_json::from_str(&row.map_err(sql_error)?)?))
            .collect()
    }
    fn put(&mut self, kind: Kind, id: &str, value: &Value) -> Result<()> {
        let owner = value["user_id"].as_str().unwrap_or("");
        let host = value["host_id"].as_str().unwrap_or("");
        let state = value["state"].as_str().unwrap_or("");
        let expires = value["expires_at"]
            .as_str()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
            .map(|v| v.timestamp_millis())
            .unwrap_or(i64::MAX);
        self.connection.execute(&format!("INSERT INTO {}(id,owner,host,state,expires_ms,data) VALUES(?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET owner=excluded.owner,host=excluded.host,state=excluded.state,expires_ms=excluded.expires_ms,data=excluded.data", kind.table()),
            params![id, owner, host, state, expires, serde_json::to_string(value)?]).map_err(sql_error)?;
        Ok(())
    }
    fn delete(&mut self, kind: Kind, id: &str) -> Result<()> {
        self.connection
            .execute(&format!("DELETE FROM {} WHERE id=?", kind.table()), [id])
            .map_err(sql_error)?;
        Ok(())
    }
    fn delete_owned(&mut self, kind: Kind, owner: &str) -> Result<()> {
        if owner.is_empty() || !matches!(kind, Kind::Credential | Kind::Lease | Kind::Grant) {
            return Err(Error::Schema);
        }
        self.connection
            .execute(
                &format!("DELETE FROM {} WHERE owner=?", kind.table()),
                [owner],
            )
            .map_err(sql_error)?;
        Ok(())
    }
    fn secret(&self, id: &str) -> Result<Option<Vec<u8>>> {
        self.connection
            .prepare_cached("SELECT value FROM secrets WHERE id=?")
            .map_err(sql_error)?
            .query_row([id], |row| row.get(0))
            .optional()
            .map_err(sql_error)
    }
    fn save_secret(&mut self, id: &str, bytes: &[u8]) -> Result<()> {
        self.connection.execute("INSERT INTO secrets VALUES(?,?) ON CONFLICT(id) DO UPDATE SET value=excluded.value", params![id, bytes]).map_err(sql_error)?;
        Ok(())
    }
    fn remove_secret(&mut self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM secrets WHERE id=?", [id])
            .map_err(sql_error)?;
        Ok(())
    }
    fn consume_nonce(&mut self, digest: &str, expires_ms: i64, now_ms: i64) -> Result<()> {
        if !(1..=120_000).contains(&expires_ms.saturating_sub(now_ms)) {
            return Err(Error::Unauthorized);
        }
        self.connection
            .prepare_cached("DELETE FROM nonces WHERE expires_ms<=?")
            .map_err(sql_error)?
            .execute([now_ms])
            .map_err(sql_error)?;
        let count: i64 = self
            .connection
            .prepare_cached("SELECT count(*) FROM nonces")
            .map_err(sql_error)?
            .query_row([], |row| row.get(0))
            .map_err(sql_error)?;
        if count >= 65_536 {
            return Err(Error::Capacity("control_capacity_exceeded"));
        }
        let inserted = self
            .connection
            .prepare_cached("INSERT INTO nonces VALUES(?,?) ON CONFLICT(id) DO NOTHING")
            .map_err(sql_error)?
            .execute(params![digest, expires_ms])
            .map_err(sql_error)?;
        if inserted == 0 {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }
    fn audit(&mut self, actor: &str, action: &str, object: &str, at: &str) -> Result<()> {
        self.connection
            .execute(
                "INSERT INTO audit(at,actor,action,object) VALUES(?,?,?,?)",
                params![at, actor, action, object],
            )
            .map_err(sql_error)?;
        self.connection.execute("DELETE FROM audit WHERE sequence<=(SELECT coalesce(max(sequence),0)-10000 FROM audit)", []).map_err(sql_error)?;
        Ok(())
    }
    fn audit_page(&self, before: i64, limit: usize) -> Result<Vec<AuditEntry>> {
        let through = if before == 0 {
            i64::MAX
        } else {
            before.saturating_sub(1)
        };
        let mut statement = self.connection.prepare_cached(
            "SELECT sequence,at,actor,action,object FROM audit WHERE sequence<=? ORDER BY sequence DESC LIMIT ?"
        ).map_err(sql_error)?;
        let rows = statement
            .query_map(params![through, limit as i64], |row| {
                Ok(AuditEntry {
                    sequence: row.get(0)?,
                    at: row.get(1)?,
                    actor: row.get(2)?,
                    action: row.get(3)?,
                    object: row.get(4)?,
                })
            })
            .map_err(sql_error)?;
        rows.map(|row| row.map_err(sql_error)).collect()
    }
    fn revision(&mut self, advance: bool) -> Result<u64> {
        if advance {
            self.connection.execute("UPDATE metadata SET revision=revision+1 WHERE id=1 AND revision<9223372036854775807", []).map_err(sql_error)?;
        }
        let revision: i64 = self
            .connection
            .query_row("SELECT revision FROM metadata WHERE id=1", [], |row| {
                row.get(0)
            })
            .map_err(sql_error)?;
        revision
            .try_into()
            .map_err(|_| Error::Storage("negative revision".into()))
    }
    fn counts(&self) -> Result<BTreeMap<String, u64>> {
        let mut output = BTreeMap::new();
        for kind in [
            Kind::User,
            Kind::Resource,
            Kind::Device,
            Kind::Lease,
            Kind::Host,
            Kind::Grant,
            Kind::Remote,
        ] {
            let count: i64 = match kind {
                Kind::Device => self.connection.query_row("SELECT count(*) FROM devices WHERE coalesce(json_extract(data,'$.client_type'),'')!='admin'", [], |row|row.get(0)),
                Kind::Lease => self.connection.query_row("SELECT count(*) FROM vpn_leases WHERE expires_ms>?",[netgo_domain::now().timestamp_millis()],|row|row.get(0)),
                Kind::Remote => self.connection.query_row("SELECT count(*) FROM remote_sessions WHERE state='active' AND expires_ms>?",[netgo_domain::now().timestamp_millis()],|row|row.get(0)),
                _ => self.connection.query_row(&format!("SELECT count(*) FROM {}",kind.table()), [], |row|row.get(0)),
            }.map_err(sql_error)?;
            output.insert(
                kind.table().into(),
                count.try_into().map_err(|_| Error::Schema)?,
            );
        }
        Ok(output)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn path(name: &str) -> std::path::PathBuf {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.cache/tests/rust-rewrite/store");
        std::fs::create_dir_all(&root).unwrap();
        root.join(format!("{name}-{}.sqlite", netgo_domain::crypto::id()))
    }
    #[test]
    fn owner_page_and_bulk_revoke_preserve_other_accounts_and_rollback() {
        let store = Sqlite::open(&path("owner-revoke")).unwrap();
        transaction(&store, true, |unit| {
            for owner in ["a", "b"] {
                unit.put(Kind::User, owner, &serde_json::json!({"id":owner}))?;
                unit.put(Kind::Device, owner, &serde_json::json!({"user_id":owner}))?;
                for index in 0..260 {
                    let id = format!("{index:03}{owner}");
                    unit.put(
                        Kind::Credential,
                        &id,
                        &serde_json::json!({
                            "id":id, "user_id":owner, "device_id":owner
                        }),
                    )?;
                }
            }
            assert_eq!(
                unit.list(Kind::Credential, Some("a"), "258a", 8)?,
                [serde_json::json!({"id":"259a", "user_id":"a", "device_id":"a"})]
            );
            assert!(unit.delete_owned(Kind::User, "a").is_err());
            assert!(unit.delete_owned(Kind::Credential, "").is_err());
            Ok(())
        })
        .unwrap();
        let rollback: Result<()> = transaction(&store, true, |unit| {
            unit.delete_owned(Kind::Credential, "a")?;
            Err(Error::Cancelled)
        });
        assert!(rollback.is_err());
        transaction(&store, true, |unit| {
            assert_eq!(unit.list(Kind::Credential, Some("a"), "", 300)?.len(), 260);
            unit.delete_owned(Kind::Credential, "a")?;
            assert!(unit.list(Kind::Credential, Some("a"), "", 1)?.is_empty());
            assert_eq!(unit.list(Kind::Credential, None, "", 600)?.len(), 260);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rollback_and_reopen_preserve_committed_rows() {
        let file = path("transaction");
        let store = Sqlite::open(&file).unwrap();
        transaction(&store, true, |unit| {
            unit.put(
                Kind::Resource,
                "resource",
                &serde_json::json!({"id":"resource","name":"first"}),
            )
        })
        .unwrap();
        let failed: Result<()> = transaction(&store, true, |unit| {
            unit.put(
                Kind::Resource,
                "resource",
                &serde_json::json!({"id":"resource","name":"second"}),
            )?;
            Err(Error::Invalid("cancelled"))
        });
        assert!(failed.is_err());
        drop(store);
        let store = Sqlite::open(&file).unwrap();
        let resource = transaction(&store, false, |unit| unit.get(Kind::Resource, "resource"))
            .unwrap()
            .unwrap();
        assert_eq!(resource["name"], "first");
    }
    #[test]
    fn startup_probe_never_initializes_or_overwrites_the_database() {
        let file = path("bootstrap");
        assert!(Sqlite::has_users(&file).is_err());
        assert!(!file.exists());
        let store = Sqlite::open(&file).unwrap();
        assert!(!Sqlite::has_users(&file).unwrap());
        transaction(&store, true, |unit| {
            unit.put(Kind::User, "admin", &serde_json::json!({"id":"admin"}))
        })
        .unwrap();
        assert!(Sqlite::has_users(&file).unwrap());
        drop(store);
        assert!(Sqlite::has_users(&file).unwrap());
    }

    #[test]
    fn incompatible_database_is_rejected_before_mutation() {
        let file = path("old");
        let database = Connection::open(&file).unwrap();
        database
            .execute_batch("CREATE TABLE old(id INTEGER);PRAGMA user_version=10;")
            .unwrap();
        drop(database);
        let before = std::fs::read(&file).unwrap();
        assert!(matches!(Sqlite::has_users(&file), Err(Error::Schema)));
        assert!(matches!(Sqlite::open(&file), Err(Error::Schema)));
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
    #[test]
    fn delayed_delivery_releases_the_writer_and_preserves_order() {
        let store = Sqlite::open(&path("ordered")).unwrap();
        let (sent, received) = mpsc::channel();
        let (ready, wait) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        std::thread::scope(|scope| {
            let first = sent.clone();
            let db = &store;
            scope.spawn(move || {
                transaction(db, true, |unit| {
                    unit.revision(true)?;
                    unit.after_commit(Box::new(move || {
                        ready.send(()).unwrap();
                        blocked
                            .recv_timeout(std::time::Duration::from_secs(3))
                            .unwrap();
                        first.send(1).unwrap();
                        Ok(())
                    }));
                    Ok(())
                })
                .unwrap()
            });
            wait.recv().unwrap();
            assert_eq!(
                transaction(db, false, |unit| unit.revision(false)).unwrap(),
                1
            );
            assert_eq!(
                transaction(db, true, |unit| unit.revision(true)).unwrap(),
                2
            );
            scope.spawn(move || {
                transaction(db, true, |unit| {
                    unit.after_commit(Box::new(move || {
                        sent.send(2).unwrap();
                        Ok(())
                    }));
                    Ok(())
                })
                .unwrap()
            });
            release.send(()).unwrap();
        });
        assert_eq!(received.into_iter().collect::<Vec<_>>(), vec![1, 2]);
    }
    #[test]
    fn commit_failure_never_delivers_policy() {
        let store = Sqlite::open(&path("fence")).unwrap();
        let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hook = closed.clone();
        let result = transaction(&store, true, |unit| {
            unit.after_commit(Box::new(move || {
                hook.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }));
            unit.put(
                Kind::Device,
                "device",
                &serde_json::json!({"user_id":"missing"}),
            )
        });
        assert!(result.is_err());
        assert!(!closed.load(std::sync::atomic::Ordering::SeqCst));
    }
}
