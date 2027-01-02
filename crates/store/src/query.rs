//! Bounded read models. All values are bound parameters, including cursors.
use super::{Kind, UnitOfWork, sql_error};
use netgo_domain::{CAP_VIEW, Result, zero_time};
use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde_json::Value;

pub(super) const INDEXES:&str="
CREATE INDEX IF NOT EXISTS devices_owner ON devices(owner,id);
CREATE INDEX IF NOT EXISTS credentials_owner ON credentials(owner,id);
CREATE INDEX IF NOT EXISTS vpn_leases_owner ON vpn_leases(owner,id);
CREATE INDEX IF NOT EXISTS remote_grants_owner ON remote_grants(owner,id);
CREATE INDEX IF NOT EXISTS peers_owner ON peers(owner,id);
CREATE INDEX IF NOT EXISTS users_expiry ON users(expires_ms);
CREATE INDEX IF NOT EXISTS credentials_expiry ON credentials(expires_ms);
CREATE INDEX IF NOT EXISTS vpn_leases_expiry ON vpn_leases(expires_ms);
CREATE INDEX IF NOT EXISTS remote_sessions_expiry ON remote_sessions(expires_ms);
CREATE INDEX IF NOT EXISTS operations_expiry ON operations(expires_ms);
CREATE INDEX IF NOT EXISTS credential_device ON credentials(device_id);
CREATE INDEX IF NOT EXISTS lease_device ON vpn_leases(device_id,expires_ms);
CREATE INDEX IF NOT EXISTS client_devices ON devices(owner) WHERE coalesce(json_extract(data,'$.client_type'),'')!='admin';
CREATE INDEX IF NOT EXISTS live_controller_sessions ON remote_sessions(live_controller) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS live_user_sessions ON remote_sessions(owner,expires_ms) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS live_grant_sessions ON remote_sessions(json_extract(data,'$.grant_id')) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS live_controller_lease ON remote_sessions(json_extract(data,'$.controller_lease')) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS live_host_lease ON remote_sessions(json_extract(data,'$.host_lease')) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS operation_owner_expiry ON operations(owner,expires_ms);
CREATE INDEX IF NOT EXISTS grant_host ON remote_grants(host,id);
CREATE INDEX IF NOT EXISTS history_cursor ON remote_sessions(replace(json_extract(data,'$.created_at'),'Z','+00:00') DESC,id DESC) WHERE state='closed';
CREATE INDEX IF NOT EXISTS history_expiry ON remote_sessions(replace(json_extract(data,'$.closed_at'),'Z','+00:00'),id) WHERE state='closed';";

// Avoid optional-parameter OR expressions that prevent an index seek.
const GRANTS: &str = "SELECT data FROM remote_grants WHERE id>?1 ORDER BY id LIMIT 51";
const HOST_GRANTS: &str =
    "SELECT data FROM remote_grants WHERE id>?1 AND host=?2 ORDER BY id LIMIT 51";
const OWNER_GRANTS: &str =
    "SELECT data FROM remote_grants WHERE id>?1 AND owner=?2 ORDER BY id LIMIT 51";
const EXACT_GRANT: &str =
    "SELECT data FROM remote_grants WHERE id>?1 AND host=?2 AND owner=?3 ORDER BY id LIMIT 51";

// Match the UTC normalization in both partial indexes. Unnormalized timestamps
// sort a whole second ending in Z after its fractional successors.
const HISTORY: &str = "SELECT data FROM remote_sessions WHERE state='closed'
    AND replace(json_extract(data,'$.closed_at'),'Z','+00:00')>?1
    AND (replace(json_extract(data,'$.created_at'),'Z','+00:00'),id)<(?2,?3)
    ORDER BY replace(json_extract(data,'$.created_at'),'Z','+00:00') DESC,id DESC LIMIT 51";
const OLD_HISTORY: &str = "SELECT json_quote(id) FROM remote_sessions WHERE state='closed'
    AND replace(json_extract(data,'$.closed_at'),'Z','+00:00')<=? LIMIT 1024";

pub const REMOTE_CHECK_BATCH: usize = 256;

const REMOTE_CHECKS: &str = "SELECT json_object(
    'remote',json(r.data),'credential',json(c.data),'controller',json(u.data),
    'controller_device',json(d.data),'host',json(h.data),'host_device',json(hd.data),
    'host_user',json(hu.data),'grant',json(g.data),
    'controller_lease',json(cl.data),'host_lease',json(hl.data))
    FROM remote_sessions r
    LEFT JOIN credentials c ON c.id=json_extract(r.data,'$.controller_auth')
    LEFT JOIN users u ON u.id=c.owner
    LEFT JOIN devices d ON d.id=c.device_id
    LEFT JOIN hosts h ON h.id=r.host
    LEFT JOIN devices hd ON hd.id=h.id
    LEFT JOIN users hu ON hu.id=hd.owner
    LEFT JOIN remote_grants g ON g.id=json_extract(r.data,'$.grant_id')
    LEFT JOIN vpn_leases cl ON cl.id=json_extract(r.data,'$.controller_lease')
    LEFT JOIN vpn_leases hl ON hl.id=json_extract(r.data,'$.host_lease')";

pub enum RemoteScope<'a> {
    Id(&'a str),
    Device(&'a str),
    Owner(&'a str),
    Grant(&'a str),
    Leases(&'a [String]),
}

pub enum Selection<'a> {
    Account {
        alias: &'a str,
        email: Option<&'a str>,
    },
    DeviceCount {
        owner: &'a str,
    },
    AdminDevices {
        after: &'a str,
    },
    AdminSessions {
        after: &'a str,
        now_ms: i64,
    },
    Catalog {
        kind: Kind,
        after: &'a str,
        search: &'a str,
        status: &'a str,
    },
    Impact {
        kind: Kind,
        id: &'a str,
        now_ms: i64,
    },
    UnusedAdmins,
    DeviceCredentials {
        device: &'a str,
    },
    DeviceLeases {
        device: &'a str,
    },
    DeviceSessions {
        device: &'a str,
        now_ms: i64,
    },
    ActiveLeases {
        now_ms: i64,
    },
    LeasedPeers {
        now_ms: i64,
    },
    RemoteRoutes {
        now_ms: i64,
        device: Option<&'a str>,
    },
    DevicePeers {
        device: &'a str,
        now_ms: i64,
    },
    OccupiedIps,
    Labels {
        kind: Kind,
        ids: &'a [&'a str],
    },
    Resources {
        ids: &'a [String],
    },
    PermanentAdmins,
    OperationCount {
        owner: &'a str,
        now_ms: i64,
    },
    ExpiredOperations {
        owner: &'a str,
        now_ms: i64,
    },
    ResourceUsers {
        id: &'a str,
    },
    Hosts {
        after: &'a str,
        host: Option<&'a str>,
        owner: Option<&'a str>,
        search: &'a str,
        now_ms: i64,
    },
    Grants {
        after: &'a str,
        host: Option<&'a str>,
        owner: Option<&'a str>,
    },
    RemoteMatching {
        scope: RemoteScope<'a>,
    },
    RemoteCheckPage {
        after: &'a str,
    },
    RemoteChecks {
        ids: &'a [String],
    },
    HostReservation {
        host: &'a str,
    },
    Reservations {
        host: &'a str,
        owner: &'a str,
    },
    ActiveCount {
        owner: &'a str,
        now_ms: i64,
    },
    LivePage {
        after: &'a str,
        activated: Option<bool>,
        now_ms: i64,
    },
    PageSessions {
        hosts: &'a [&'a str],
        now_ms: i64,
    },
    History {
        before: &'a str,
        since: &'a str,
    },
    OldHistory {
        before: &'a str,
    },
    Expired {
        kind: Kind,
        now_ms: i64,
    },
}

pub fn select<T: DeserializeOwned>(unit: &dyn UnitOfWork, query: Selection<'_>) -> Result<Vec<T>> {
    unit.select(query)?
        .into_iter()
        .map(|v| Ok(serde_json::from_value(v)?))
        .collect()
}

pub(super) fn run(db: &Connection, query: Selection<'_>) -> Result<Vec<Value>> {
    let rows = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<Vec<Value>> {
        let mut statement = db.prepare_cached(sql).map_err(sql_error)?;
        let rows = statement
            .query_map(args, |row| row.get::<_, String>(0))
            .map_err(sql_error)?;
        rows.map(|row| Ok(serde_json::from_str(&row.map_err(sql_error)?)?))
            .collect()
    };
    match query {
        Selection::Account { alias, email } => rows(
            "SELECT data FROM users WHERE lower(json_extract(data,'$.alias'))=lower(?1) OR lower(json_extract(data,'$.email'))=lower(?2) LIMIT 1",
            params![alias,email]),
        Selection::DeviceCount { owner } => rows(
            "SELECT CAST(count(*) AS TEXT) FROM devices WHERE owner=? AND coalesce(json_extract(data,'$.client_type'),'')!='admin'",
            params![owner]),
        Selection::AdminDevices {after} => rows(
            "SELECT json_object('id',d.id,'owner',json_extract(u.data,'$.alias'),'ip',json_extract(d.data,'$.ip'),'created_at',json_extract(d.data,'$.created_at'))
            FROM devices d JOIN users u ON u.id=d.owner WHERE d.id>? AND coalesce(json_extract(d.data,'$.client_type'),'')!='admin' ORDER BY d.id LIMIT 51",params![after]),
        Selection::AdminSessions {after,now_ms} => rows(
            "SELECT json_object('id',l.id,'device_id',l.device_id,'owner',json_extract(u.data,'$.alias'),'ip',json_extract(l.data,'$.ip'),'expires_at',json_extract(l.data,'$.expires_at'))
            FROM vpn_leases l JOIN users u ON u.id=l.owner WHERE l.id>? AND l.expires_ms>? ORDER BY l.id LIMIT 51",params![after,now_ms]),
        Selection::Catalog {kind: Kind::User,after,search,status} => rows(
            "SELECT data FROM users WHERE id>?1
             AND (?2='' OR instr(lower(json_extract(data,'$.alias')||' '||json_extract(data,'$.name')||' '||json_extract(data,'$.email')),lower(?2))>0)
             AND (?3='' OR ?3=CASE WHEN json_extract(data,'$.disabled') THEN 'disabled'
               WHEN expires_ms!=?4 AND expires_ms<=?5 THEN 'expired' ELSE 'active' END)
             ORDER BY id LIMIT 51",
            params![after,search,status,zero_time().timestamp_millis(),netgo_domain::now().timestamp_millis()]),
        Selection::Catalog {kind: Kind::Resource,after,search,status} => rows(
            "SELECT data FROM resources WHERE id>?1
             AND (?2='' OR instr(lower(json_extract(data,'$.name')||' '||json_extract(data,'$.cidr')||' '||json_extract(data,'$.protocol')||' '||json_extract(data,'$.ports')),lower(?2))>0)
             AND (?3='' OR ?3=CASE WHEN json_extract(data,'$.enabled') THEN 'enabled' ELSE 'disabled' END)
             ORDER BY id LIMIT 51",params![after,search,status]),
        Selection::Impact {kind: Kind::User,id,now_ms} => rows(
            "SELECT json_array(1,
               (SELECT count(*) FROM vpn_leases WHERE owner=?1 AND expires_ms>?2),
               (SELECT count(*) FROM remote_sessions WHERE state!='closed' AND expires_ms>?2
                  AND (owner=?1 OR host IN (SELECT id FROM devices WHERE owner=?1))))
             FROM users WHERE id=?1",params![id,now_ms]),
        Selection::Impact {kind: Kind::Grant,id,now_ms} => rows(
            "SELECT json_array(1,0,
               (SELECT count(*) FROM remote_sessions WHERE state!='closed' AND expires_ms>?2
                  AND json_extract(data,'$.grant_id')=?1))
             FROM remote_grants WHERE id=?1",params![id,now_ms]),
        Selection::Impact {kind: Kind::Resource,id,now_ms} => rows(
            "WITH affected AS MATERIALIZED (
               SELECT l.id FROM vpn_leases l WHERE l.expires_ms>?2
                 AND EXISTS (SELECT 1 FROM json_each(l.data,'$.resources') WHERE json_extract(value,'$.id')=?1)
             )
             SELECT json_array(
               (SELECT count(*) FROM users u WHERE EXISTS (SELECT 1 FROM json_each(u.data,'$.resources') WHERE value=?1)),
               (SELECT count(*) FROM affected),
               (SELECT count(*) FROM remote_sessions WHERE state!='closed' AND expires_ms>?2 AND
                 (json_extract(data,'$.controller_lease') IN affected OR json_extract(data,'$.host_lease') IN affected)))
             FROM resources WHERE id=?1",params![id,now_ms]),
        Selection::Catalog {..} | Selection::Impact {..} => Err(netgo_domain::Error::Invalid("invalid_request")),
        Selection::UnusedAdmins => rows(
            "SELECT json_quote(d.id) FROM devices d WHERE json_extract(d.data,'$.client_type')='admin'
            AND NOT EXISTS(SELECT 1 FROM credentials c WHERE c.device_id=d.id) LIMIT 1024",params![]),
        Selection::DeviceCredentials {device} => rows("SELECT json_quote(id) FROM credentials WHERE device_id=?",params![device]),
        Selection::DeviceLeases {device} => rows("SELECT data FROM vpn_leases WHERE device_id=?",params![device]),
        Selection::DeviceSessions {device,now_ms} => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND (live_controller=?1 OR host=?1) AND expires_ms>?2",params![device,now_ms]),
        Selection::ActiveLeases {now_ms} => rows("SELECT data FROM vpn_leases WHERE expires_ms>? ORDER BY id",params![now_ms]),
        Selection::LeasedPeers {now_ms} => rows(
            "SELECT p.data FROM vpn_leases l JOIN peers p ON p.id=json_extract(l.data,'$.peer_id') AND p.device_id=l.device_id WHERE l.expires_ms>? ORDER BY p.id",params![now_ms]),
        Selection::DevicePeers {device,now_ms} => rows(
            "SELECT p.data FROM peers p WHERE p.device_id IN (
                SELECT CASE WHEN live_controller=?1 THEN host ELSE live_controller END
                FROM remote_sessions WHERE state!='closed' AND (live_controller=?1 OR host=?1) AND expires_ms>?2
             ) ORDER BY p.id", params![device, now_ms]),
        Selection::RemoteRoutes {now_ms,device} => rows(
            "SELECT json_object('id',r.id,'controller_ip',json_extract(c.data,'$.ip'),
              'host_ip',json_extract(h.data,'$.ip'),'port',json_extract(s.data,'$.port'))
             FROM remote_sessions r JOIN devices c ON c.id=r.live_controller
             JOIN devices h ON h.id=r.host JOIN hosts s ON s.id=r.host
             WHERE r.state!='closed' AND r.expires_ms>?1 AND (?2 IS NULL OR r.live_controller=?2 OR r.host=?2)
             ORDER BY r.id",params![now_ms,device]),
        Selection::PermanentAdmins => rows("SELECT data FROM users WHERE json_extract(data,'$.role')='admin' AND expires_ms=?",params![zero_time().timestamp_millis()]),
        Selection::OperationCount {owner,now_ms} => rows("SELECT CAST(count(*) AS TEXT) FROM operations WHERE owner=? AND expires_ms>?",params![owner,now_ms]),
        Selection::ExpiredOperations {owner,now_ms} => rows("SELECT json_quote(id) FROM operations WHERE owner=? AND expires_ms<=?",params![owner,now_ms]),
        Selection::OccupiedIps => rows("SELECT json_quote(json_extract(data,'$.ip')) FROM peers",params![]),
        Selection::ResourceUsers {id} => rows("SELECT data FROM users WHERE EXISTS (SELECT 1 FROM json_each(data,'$.resources') WHERE value=?)",params![id]),
        Selection::Hosts {
            after,
            host,
            owner,
            search,
            now_ms,
        } => {
            let never = zero_time().timestamp_millis();
            rows("SELECT json_object('id',h.id,'host',json(h.data),'grant',json(g.data),
                    'busy',EXISTS (SELECT 1 FROM remote_sessions s WHERE s.host=h.id AND s.state!='closed' AND s.expires_ms>?5),
                    'leased',EXISTS (SELECT 1 FROM vpn_leases l WHERE l.device_id=d.id AND l.owner=d.owner
                       AND l.expires_ms>?5 AND json_extract(l.data,'$.peer_id')=json_extract(d.data,'$.peer_id')
                       AND json_extract(l.data,'$.ip')=json_extract(d.data,'$.ip')))
                FROM hosts h JOIN devices d ON d.id=h.id LEFT JOIN remote_grants g ON g.owner=?3 AND g.host=h.id
                WHERE h.id>?1 AND (?2 IS NULL OR h.id=?2)
                AND (?3 IS NULL OR ((g.expires_ms=?4 OR g.expires_ms>?5) AND (json_extract(g.data,'$.capabilities') & ?6)!=0))
                AND (?7='' OR instr(lower(h.id||' '||json_extract(h.data,'$.name')||' '||json_extract(h.data,'$.platform')),lower(?7))>0)
                ORDER BY h.id LIMIT ?8",params![after,host,owner,never,now_ms,CAP_VIEW,search,netgo_domain::HOST_PAGE_SIZE as i64 + 1])
        }
        Selection::Labels { kind, ids } => {
            let (table, key) = match kind {
                Kind::User => ("users","alias"),
                Kind::Host => ("hosts","name"),
                Kind::Resource => ("resources","name"),
                _ => return Err(netgo_domain::Error::Schema),
            };
            rows(&format!("SELECT json_array(id,json_extract(data,'$.{key}')) FROM {table} WHERE id IN (SELECT value FROM json_each(?))"),
                params![serde_json::to_string(ids)?])
        }
        Selection::Resources { ids } => rows(
            "SELECT r.data FROM json_each(?) item JOIN resources r ON r.id=item.value WHERE json_extract(r.data,'$.enabled') ORDER BY item.key",
            params![serde_json::to_string(ids)?]),
        Selection::Grants { after, host, owner } => match (host, owner) {
            (Some(host), Some(owner)) => rows(EXACT_GRANT, params![after, host, owner]),
            (Some(host), None) => rows(HOST_GRANTS, params![after, host]),
            (None, Some(owner)) => rows(OWNER_GRANTS, params![after, owner]),
            (None, None) => rows(GRANTS, params![after]),
        },
        Selection::ActiveCount { owner, now_ms } => rows(
            "SELECT CAST(count(*) AS TEXT) FROM remote_sessions WHERE state!='closed' AND owner=? AND expires_ms>?",
            params![owner, now_ms],
        ),
        Selection::HostReservation { host } => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND host=?",
            params![host],
        ),
        Selection::Reservations { host, owner } => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND (host=?1 OR owner=?2)",
            params![host,owner],
        ),
        Selection::RemoteMatching { scope } => match scope {
            RemoteScope::Id(id) => rows("SELECT data FROM remote_sessions WHERE state!='closed' AND id=?",params![id]),
            RemoteScope::Device(id) => rows("SELECT data FROM remote_sessions WHERE state!='closed' AND (live_controller=?1 OR host=?1)",params![id]),
            RemoteScope::Owner(id) => rows("SELECT data FROM remote_sessions WHERE state!='closed' AND (owner=?1 OR host IN (SELECT id FROM devices WHERE owner=?1))",params![id]),
            RemoteScope::Grant(id) => rows("SELECT data FROM remote_sessions WHERE state!='closed' AND json_extract(data,'$.grant_id')=?",params![id]),
            RemoteScope::Leases(ids) => rows("SELECT data FROM remote_sessions WHERE state!='closed' AND (json_extract(data,'$.controller_lease') IN (SELECT value FROM json_each(?1)) OR json_extract(data,'$.host_lease') IN (SELECT value FROM json_each(?1)))",params![serde_json::to_string(ids)?]),
        },
        Selection::RemoteCheckPage { after } => rows(
            &format!("{REMOTE_CHECKS} WHERE r.state!='closed' AND r.host>? ORDER BY r.host LIMIT {REMOTE_CHECK_BATCH}"),
            params![after],
        ),
        Selection::RemoteChecks { ids } => rows(
            &format!("{REMOTE_CHECKS} WHERE r.id IN (SELECT value FROM json_each(?)) AND r.state!='closed'"),
            params![serde_json::to_string(ids)?],
        ),
        // remote_host_active is unique for unclosed rows. Use it as a stable
        // cursor without scanning unrelated hosts or retained history.
        Selection::LivePage { after, activated, now_ms } => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND host>?1 AND expires_ms>?2
             AND (?3 IS NULL OR (state='active')=?3) ORDER BY host LIMIT 51",
            params![after, now_ms, activated],
        ),
        Selection::PageSessions { hosts, now_ms } => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND host IN (SELECT value FROM json_each(?)) AND expires_ms>? ORDER BY id",
            params![serde_json::to_string(hosts)?, now_ms],
        ),
        Selection::History { before, since } => {
            let (time, id) = before.split_once('|').unwrap_or(("~", ""));
            rows(HISTORY, params![since, time, id])
        }
        Selection::OldHistory { before } => rows(OLD_HISTORY, params![before]),
        Selection::Expired { kind, now_ms } => rows(
            &format!(
                "SELECT json_quote(id) FROM {} WHERE expires_ms<=? ORDER BY expires_ms LIMIT 1024",
                kind.table()
            ),
            params![now_ms],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Sqlite, transaction};
    use serde_json::json;

    #[test]
    fn revocations_target_both_roles_and_include_expired_reservations() {
        let db = Sqlite::open(&crate::tests::path("revocations")).unwrap();
        transaction(&db, true, |unit| {
            for id in ["a", "b"] {
                unit.put(Kind::User, id, &json!({"id":id}))?;
            }
            for (id, owner) in [
                ("own-host", "a"),
                ("own-controller", "a"),
                ("other-1", "b"),
                ("other-2", "b"),
                ("other-3", "b"),
                ("expired", "b"),
                ("closed-host", "b"),
            ] {
                unit.put(Kind::Device, id, &json!({"user_id":owner}))?;
                unit.put(Kind::Host, id, &json!({"id":id}))?;
            }
            for (
                id,
                host,
                controller,
                owner,
                state,
                grant,
                controller_lease,
                host_lease,
                expires,
            ) in [
                (
                    "controller-owned",
                    "other-1",
                    "own-controller",
                    "a",
                    "active",
                    "ga",
                    "ca",
                    "ha",
                    "2030-01-01T00:00:00Z",
                ),
                (
                    "host-owned",
                    "own-host",
                    "other-2",
                    "b",
                    "issued",
                    "gb",
                    "cb",
                    "hb",
                    "2030-01-01T00:00:00Z",
                ),
                (
                    "unrelated",
                    "other-3",
                    "other-2",
                    "b",
                    "active",
                    "gc",
                    "cc",
                    "hc",
                    "2030-01-01T00:00:00Z",
                ),
                (
                    "expired",
                    "expired",
                    "other-2",
                    "b",
                    "issued",
                    "gd",
                    "cd",
                    "hd",
                    "2020-01-01T00:00:00Z",
                ),
                (
                    "closed",
                    "closed-host",
                    "own-controller",
                    "a",
                    "closed",
                    "ga",
                    "ca",
                    "ha",
                    "2030-01-01T00:00:00Z",
                ),
            ] {
                unit.put(
                    Kind::Remote,
                    id,
                    &json!({
                        "id":id, "host_id":host, "controller_id":controller, "user_id":owner,
                        "state":state, "grant_id":grant, "controller_lease":controller_lease,
                        "host_lease":host_lease, "expires_at":expires,
                    }),
                )?;
            }
            let lease_ids = ["ca".into(), "hb".into()];
            let ids = |scope| -> Result<Vec<String>> {
                let mut ids: Vec<String> = unit
                    .select(Selection::RemoteMatching { scope })?
                    .into_iter()
                    .map(|row| row["id"].as_str().unwrap().to_owned())
                    .collect();
                ids.sort();
                Ok(ids)
            };
            assert_eq!(
                ids(RemoteScope::Owner("a"))?,
                ["controller-owned", "host-owned"]
            );
            assert_eq!(
                ids(RemoteScope::Device("own-controller"))?,
                ["controller-owned"]
            );
            assert_eq!(ids(RemoteScope::Device("own-host"))?, ["host-owned"]);
            assert_eq!(ids(RemoteScope::Grant("ga"))?, ["controller-owned"]);
            assert_eq!(
                ids(RemoteScope::Leases(&lease_ids))?,
                ["controller-owned", "host-owned"]
            );
            assert_eq!(ids(RemoteScope::Device("expired"))?, ["expired"]);
            assert!(ids(RemoteScope::Id("closed"))?.is_empty());
            assert!(ids(RemoteScope::Leases(&[]))?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn remote_check_pages_are_bounded_and_preserve_missing_dependencies() {
        let db = Sqlite::open(&crate::tests::path("remote-checks")).unwrap();
        transaction(&db, true, |unit| {
            unit.put(Kind::User, "u", &json!({"id":"u"}))?;
            unit.put(Kind::Device, "controller", &json!({"user_id":"u"}))?;
            for index in 0..=REMOTE_CHECK_BATCH {
                let host = format!("h{index:04}");
                let id = format!("r{index:04}");
                unit.put(Kind::Device, &host, &json!({"user_id":"u"}))?;
                unit.put(Kind::Host, &host, &json!({"id":host}))?;
                unit.put(
                    Kind::Remote,
                    &id,
                    &json!({
                        "id":id, "user_id":"u", "host_id":host, "controller_id":"controller",
                        "state":"issued", "controller_auth":"missing", "grant_id":"missing",
                        "controller_lease":"missing", "host_lease":"missing",
                    }),
                )?;
            }
            let first = unit.select(Selection::RemoteCheckPage { after: "" })?;
            assert_eq!(first.len(), REMOTE_CHECK_BATCH);
            assert_eq!(first[0]["remote"]["id"], "r0000");
            assert!(first[0]["credential"].is_null());
            assert!(first[0]["grant"].is_null());
            assert!(first[0]["controller_lease"].is_null());
            assert_eq!(first[0]["host"]["id"], "h0000");
            assert_eq!(first[0]["host_user"]["id"], "u");
            let after = first.last().unwrap()["remote"]["host_id"].as_str().unwrap();
            let second = unit.select(Selection::RemoteCheckPage { after })?;
            assert_eq!(second.len(), 1);
            assert_eq!(second[0]["remote"]["id"], "r0256");
            let selected = unit.select(Selection::RemoteChecks {
                ids: &["r0001".into(), "missing".into()],
            })?;
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0]["remote"]["id"], "r0001");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn catalog_filters_before_paging_and_counts_distinct_impact() {
        let db = Sqlite::open(&crate::tests::path("catalog")).unwrap();
        transaction(&db, true, |unit| {
            for index in 0..54 {
                let id = format!("u{index:02}");
                unit.put(Kind::User, &id, &json!({"id":id,"alias":id,"name":"Team","email":format!("{index}@office"),
                    "resources":if index == 53 {vec!["nas"]} else {vec![]},
                    "disabled":index == 51,"expires_at":if index == 52 {"2021-01-01T00:00:00Z"} else {"0001-01-01T00:00:00Z"}}))?;
            }
            unit.put(Kind::Resource, "nas", &json!({"id":"nas","name":"NAS","cidr":"10.1.0.5/32","enabled":true,"protocol":"tcp","ports":[445]}))?;
            unit.put(Kind::Device, "pc", &json!({"user_id":"u53"}))?;
            unit.put(Kind::Host, "pc", &json!({"id":"pc"}))?;
            unit.put(Kind::Grant, "g", &json!({"user_id":"u53","host_id":"pc"}))?;
            unit.put(Kind::Lease, "a", &json!({"device_id":"pc","user_id":"u53","resources":[{"id":"nas"}]}))?;
            for state in ["issued", "closed"] {
                unit.put(Kind::Remote, state, &json!({"host_id":"pc","controller_id":"pc","user_id":"u53","state":state,
                    "grant_id":"g","controller_lease":"a","host_lease":"a"}))?;
            }
            let find = |kind, search, status| unit.select(Selection::Catalog {kind,after:"",search,status});
            assert_eq!(find(Kind::User,"team","disabled")?[0]["id"],"u51");
            assert_eq!(find(Kind::User,"","expired")?[0]["id"],"u52");
            assert_eq!(find(Kind::User,"53@OFF","active")?[0]["id"],"u53");
            for query in ["10.1","445","TCP","nas"] {
                assert_eq!(find(Kind::Resource,query,"enabled")?.len(),1);
            }
            for (kind,id,leases) in [(Kind::Resource,"nas",1),(Kind::User,"u53",1),(Kind::Grant,"g",0)] {
                let impact = unit.select(Selection::Impact {kind,id,now_ms:1})?;
                assert_eq!(impact, [json!([1,leases,1])]);
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    fn grant_and_history_queries_seek_without_temporary_sorts() {
        let db = Sqlite::open(&crate::tests::path("history-index")).unwrap();
        let connection = db.connection.lock().unwrap();
        let plan = |query: &str, args: &[&str]| {
            connection
                .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
                .unwrap()
                .query_map(rusqlite::params_from_iter(args), |row| {
                    row.get::<_, String>(3)
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
                .join("\n")
        };
        for (query, args, index) in [
            (GRANTS, &["cursor"][..], "id>?"),
            (HOST_GRANTS, &["cursor", "h"][..], "grant_host"),
            (OWNER_GRANTS, &["cursor", "u"][..], "remote_grants_owner"),
            (EXACT_GRANT, &["cursor", "h", "u"][..], "grant_binding"),
        ] {
            let grant = plan(query, args);
            assert!(
                grant.contains("SEARCH") && grant.contains(index) && !grant.contains("TEMP B-TREE"),
                "{query}: {grant}"
            );
        }
        let expiry = plan(OLD_HISTORY, &["2025-02-02T00:00:00+00:00"]);
        assert!(
            expiry.contains("SEARCH") && expiry.contains("history_expiry"),
            "{expiry}"
        );
        let page = plan(HISTORY, &["2025-02-01", "~", ""]);
        assert!(
            page.contains("history_cursor") && !page.contains("TEMP B-TREE"),
            "{page}"
        );
    }

    #[test]
    fn inventory_paging_permissions_and_history_are_independent() {
        let db = Sqlite::open(&crate::tests::path("inventory")).unwrap();
        transaction(&db,true,|unit|{
            unit.put(Kind::User,"u",&json!({"id":"u"}))?;
            for index in 0..52 {
                let id=format!("h{index:02}");
                unit.put(Kind::Device,&id,&json!({"user_id":"u"}))?;
                unit.put(Kind::Host,&id,&json!({"id":id,"name":id,"platform":"linux"}))?;
                let expiry=if index==1{"2020-01-01T00:00:00Z"}else{"0001-01-01T00:00:00Z"};
                unit.put(Kind::Grant,&id,&json!({"host_id":id,"user_id":"u","capabilities":1,"expires_at":expiry}))?;
            }
            let hosts=unit.select(Selection::Hosts{after:"",host:None,owner:Some("u"),search:"LINUX",now_ms:1700000000000})?;
            assert_eq!(hosts.len(),51);
            assert_eq!(hosts[1]["id"],"h02");
            assert_eq!(unit.select(Selection::Grants{after:"h49",host:None,owner:Some("u")})?.len(),2);
            let grants = |after,host,owner| unit.select(Selection::Grants{after,host,owner});
            assert_eq!(grants("",None,None)?.len(),51);
            assert_eq!(grants("",Some("h51"),None)?.len(),1);
            assert_eq!(grants("h50",Some("h51"),Some("u"))?[0]["host_id"],"h51");
            assert!(grants("h51",Some("h51"),None)?.is_empty());
            assert!(grants("",Some("h51"),Some("other"))?.is_empty());
            for (id,host,state,generation) in [("a","h00","active",1),("b","h51","issued",2),("c","h00","closed",8),("d","h00","closed",9)]{
                unit.put(Kind::Remote,id,&json!({"id":id,"host_id":host,"controller_id":"h00","user_id":"u","state":state,"generation":generation,
                    "expires_at":"2030-01-01T00:00:00Z","closed_at":"2025-02-02T00:00:00Z","created_at":"2025-02-01T00:00:00Z"}))?;
            }
            assert_eq!(unit.select(Selection::PageSessions{hosts:&["h00"],now_ms:1700000000000})?.len(),1);
            let live = |after, activated, now_ms| unit.select(Selection::LivePage{after,activated,now_ms});
            assert_eq!(live("", None, 1700000000000)?.len(), 2);
            assert_eq!(live("", Some(true), 1700000000000)?[0]["id"], "a");
            assert_eq!(live("", Some(false), 1700000000000)?[0]["host_id"], "h51");
            assert_eq!(live("h00", None, 1700000000000)?.len(), 1);
            assert!(live("h00", Some(true), 1700000000000)?.is_empty());
            assert!(live("", None, 2000000000000)?.is_empty());
            assert_eq!(unit.select(Selection::Hosts{after:"",host:Some("h00"),owner:None,search:"",now_ms:1700000000000})?[0]["busy"],1);
            let history=unit.select(Selection::History{before:"2025-02-01T00:00:00+00:00|d",since:"2025-01-01"})?;
            assert_eq!(history.len(),1);
            assert_eq!(history[0]["id"],"c");
            let expired = |before| unit.select(Selection::OldHistory { before });
            assert!(expired("2025-02-01T23:59:59.999+00:00")?.is_empty());
            assert_eq!(expired("2025-02-02T00:00:00+00:00")?.len(), 2);
            assert!(unit.select(Selection::History{before:"",since:"2025-02-02T00:00:00+00:00"})?.is_empty());
            assert_eq!(unit.select(Selection::Expired{kind:Kind::Remote,now_ms:1800000000000})?.len(),0);
            Ok(())
        }).unwrap();
    }
}
