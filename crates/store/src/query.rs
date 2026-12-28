//! Bounded read models. All values are bound parameters, including cursors.
use super::{Kind, UnitOfWork, sql_error};
use netgo_domain::{CAP_VIEW, Result, zero_time};
use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde_json::Value;

pub(super) const INDEXES:&str="
CREATE INDEX IF NOT EXISTS credential_device ON credentials(device_id);
CREATE INDEX IF NOT EXISTS lease_device ON vpn_leases(device_id,expires_ms);
CREATE INDEX IF NOT EXISTS client_devices ON devices(owner) WHERE coalesce(json_extract(data,'$.client_type'),'')!='admin';
CREATE INDEX IF NOT EXISTS live_controller_sessions ON remote_sessions(live_controller) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS session_generation ON remote_sessions(json_extract(data,'$.controller_id'),json_extract(data,'$.generation'));
CREATE INDEX IF NOT EXISTS live_user_sessions ON remote_sessions(owner,expires_ms) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS grant_host ON remote_grants(host,id);
CREATE INDEX IF NOT EXISTS history_cursor ON remote_sessions(replace(json_extract(data,'$.created_at'),'Z','+00:00') DESC,id DESC) WHERE state='closed';";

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
    Choices {
        kind: Kind,
        after: &'a str,
        search: &'a str,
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
    DeviceIds {
        owner: &'a str,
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
    Live,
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
        Selection::Choices {kind,after,search} => rows(
            &format!("SELECT data FROM {} WHERE id>?1 AND (?2='' OR instr(lower(coalesce(json_extract(data,'$.name'),'')||' '||coalesce(json_extract(data,'$.alias'),'')),lower(?2))>0) ORDER BY id LIMIT 51",kind.table()),params![after,search]),
        Selection::UnusedAdmins => rows(
            "SELECT json_quote(d.id) FROM devices d WHERE json_extract(d.data,'$.client_type')='admin'
            AND NOT EXISTS(SELECT 1 FROM credentials c WHERE c.device_id=d.id) LIMIT 1024",params![]),
        Selection::DeviceCredentials {device} => rows("SELECT json_quote(id) FROM credentials WHERE device_id=?",params![device]),
        Selection::DeviceLeases {device} => rows("SELECT data FROM vpn_leases WHERE device_id=?",params![device]),
        Selection::DeviceSessions {device,now_ms} => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed' AND (live_controller=?1 OR host=?1) AND expires_ms>?2",params![device,now_ms]),
        Selection::ActiveLeases {now_ms} => rows("SELECT data FROM vpn_leases WHERE expires_ms>?",params![now_ms]),
        Selection::LeasedPeers {now_ms} => rows(
            "SELECT p.data FROM vpn_leases l JOIN peers p ON p.id=json_extract(l.data,'$.peer_id') AND p.device_id=l.device_id WHERE l.expires_ms>?",params![now_ms]),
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
        Selection::DeviceIds {owner} => rows("SELECT json_quote(id) FROM devices WHERE owner=? AND coalesce(json_extract(data,'$.client_type'),'')!='admin'",params![owner]),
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
            rows("SELECT json_object('id',h.id,'host',json(h.data),'owner',d.owner,'grant',json(g.data),
                    'leased',EXISTS (SELECT 1 FROM vpn_leases l WHERE l.device_id=d.id AND l.owner=d.owner
                       AND l.expires_ms>?5 AND json_extract(l.data,'$.peer_id')=json_extract(d.data,'$.peer_id')
                       AND json_extract(l.data,'$.ip')=json_extract(d.data,'$.ip')))
                FROM hosts h JOIN devices d ON d.id=h.id LEFT JOIN remote_grants g ON g.owner=?3 AND g.host=h.id
                WHERE h.id>?1 AND (?2 IS NULL OR h.id=?2)
                AND (?3 IS NULL OR ((g.expires_ms=?4 OR g.expires_ms>?5) AND (json_extract(g.data,'$.capabilities') & ?6)!=0))
                AND (?7='' OR instr(lower(h.id||' '||json_extract(h.data,'$.name')||' '||json_extract(h.data,'$.platform')),lower(?7))>0)
                ORDER BY h.id LIMIT 51",params![after,host,owner,never,now_ms,CAP_VIEW,search])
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
        Selection::Grants { after, host, owner } => rows(
            "SELECT data FROM remote_grants WHERE id>?1 AND (?2 IS NULL OR host=?2) AND (?3 IS NULL OR owner=?3) ORDER BY id LIMIT 51",
            params![after, host, owner],
        ),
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
        Selection::Live => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed'",
            params![],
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
            rows(
                "SELECT data FROM remote_sessions WHERE state='closed'
            AND replace(json_extract(data,'$.closed_at'),'Z','+00:00')>?1
            AND (replace(json_extract(data,'$.created_at'),'Z','+00:00'),id)<(?2,?3)
            ORDER BY replace(json_extract(data,'$.created_at'),'Z','+00:00') DESC,id DESC LIMIT 51",
                params![since, time, id],
            )
        }
        Selection::OldHistory { before } => rows(
            "SELECT json_quote(id) FROM remote_sessions WHERE state='closed' AND replace(json_extract(data,'$.closed_at'),'Z','+00:00')<=? LIMIT 1024",
            params![before],
        ),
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
            assert_eq!(unit.generation("h00")?,9);
            let history=unit.select(Selection::History{before:"2025-02-01T00:00:00+00:00|d",since:"2025-01-01"})?;
            assert_eq!(history.len(),1);
            assert_eq!(history[0]["id"],"c");
            assert_eq!(unit.select(Selection::OldHistory{before:"2026-01-01"})?.len(),2);
            assert_eq!(unit.select(Selection::Expired{kind:Kind::Remote,now_ms:1800000000000})?.len(),0);
            Ok(())
        }).unwrap();
    }
}
