//! Bounded read models. All values are bound parameters, including cursors.
use super::{Kind, UnitOfWork, sql_error};
use netgo_domain::{CAP_VIEW, Result, zero_time};
use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde_json::Value;

pub(super) const INDEXES:&str="
CREATE INDEX IF NOT EXISTS session_generation ON remote_sessions(json_extract(data,'$.controller_id'),json_extract(data,'$.generation'));
CREATE INDEX IF NOT EXISTS live_user_sessions ON remote_sessions(owner,expires_ms) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS live_sessions ON remote_sessions(host) WHERE state!='closed';
CREATE INDEX IF NOT EXISTS grant_host ON remote_grants(host,id);
CREATE INDEX IF NOT EXISTS history_cursor ON remote_sessions(replace(json_extract(data,'$.created_at'),'Z','+00:00') DESC,id DESC) WHERE state='closed';";

pub enum Selection<'a> {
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
    ActiveCount {
        owner: &'a str,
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
        Selection::Hosts {
            after,
            host,
            owner,
            search,
            now_ms,
        } => {
            let never = zero_time().timestamp_millis();
            rows("SELECT h.data FROM hosts h WHERE h.id>?1 AND (?2 IS NULL OR h.id=?2)
                AND (?3 IS NULL OR EXISTS (SELECT 1 FROM remote_grants g WHERE g.owner=?3 AND g.host=h.id
                  AND (g.expires_ms=?4 OR g.expires_ms>?5) AND (json_extract(g.data,'$.capabilities') & ?6)!=0))
                AND (?7='' OR instr(lower(h.id||' '||json_extract(h.data,'$.name')||' '||json_extract(h.data,'$.platform')),lower(?7))>0)
                ORDER BY h.id LIMIT 51",params![after,host,owner,never,now_ms,CAP_VIEW,search])
        }
        Selection::Grants { after, host, owner } => rows(
            "SELECT data FROM remote_grants WHERE id>?1 AND (?2 IS NULL OR host=?2) AND (?3 IS NULL OR owner=?3) ORDER BY id LIMIT 51",
            params![after, host, owner],
        ),
        Selection::ActiveCount { owner, now_ms } => rows(
            "SELECT CAST(count(*) AS TEXT) FROM remote_sessions WHERE state!='closed' AND owner=? AND expires_ms>?",
            params![owner, now_ms],
        ),
        Selection::Live => rows(
            "SELECT data FROM remote_sessions WHERE state!='closed'",
            params![],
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
