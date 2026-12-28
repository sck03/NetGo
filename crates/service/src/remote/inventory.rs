//! Paginated views for operators and clients. Never expose pending permissions as granted.
use super::*;
use crate::views::*;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct HostRow {
    host: Host,
    owner: String,
    leased: u8,
    grant: Option<RemoteGrant>,
}

fn labels<'a>(
    unit: &dyn UnitOfWork,
    kind: Kind,
    ids: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<String, String>> {
    let ids = ids.take(100).collect::<Vec<_>>();
    let pairs = select::<(String, String)>(unit, Selection::Labels { kind, ids: &ids })?;
    Ok(pairs.into_iter().collect())
}

impl Service {
    pub fn inventory(
        &self,
        principal: &Principal,
        after: &str,
        host_id: Option<&str>,
        admin: bool,
    ) -> Result<Value> {
        self.inventory_search(principal, after, host_id, admin, "")
    }
    pub fn inventory_search(
        &self,
        principal: &Principal,
        after: &str,
        host_id: Option<&str>,
        admin: bool,
        q: &str,
    ) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            let current = Self::principal(unit, &principal.token_hash, admin)?;
            let at = now();
            let rows: Vec<HostRow> = select(
                unit,
                Selection::Hosts {
                    after,
                    host: host_id,
                    owner: (!admin).then_some(current.user.id.as_str()),
                    search: q,
                    now_ms: at.timestamp_millis(),
                },
            )?;
            let page: Vec<_> = rows.iter().take(50).map(|h| h.host.id.as_str()).collect();
            let remote_rows: Vec<RemoteSession> = select(
                unit,
                Selection::PageSessions {
                    hosts: &page,
                    now_ms: at.timestamp_millis(),
                },
            )?;
            let next = if rows.len() > 50 {
                rows[49].host.id.clone()
            } else {
                String::new()
            };
            let active = if admin {
                0
            } else {
                select::<u32>(
                    unit,
                    Selection::ActiveCount {
                        owner: &current.user.id,
                        now_ms: at.timestamp_millis(),
                    },
                )?
                .into_iter()
                .next()
                .ok_or(Error::Protocol)?
            };
            let mut hosts = Vec::with_capacity(page.len());
            let visible = |r: &&RemoteSession| admin || r.user_id == current.user.id;
            let users = labels(
                unit,
                Kind::User,
                rows.iter().take(50).map(|r| r.owner.as_str()).chain(
                    remote_rows
                        .iter()
                        .filter(visible)
                        .map(|r| r.user_id.as_str()),
                ),
            )?;
            let busy: std::collections::HashSet<_> =
                remote_rows.iter().map(|r| r.host_id.as_str()).collect();
            for HostRow {
                host,
                leased,
                grant,
                ..
            } in rows.into_iter().take(50)
            {
                let status =
                    HostStatus::at(&host, at, leased != 0, busy.contains(host.id.as_str()));
                hosts.push(HostSummary::new(
                    host,
                    status,
                    grant,
                    &current.device.id,
                    current.user.max_remote_sessions,
                    active,
                ));
            }
            let sessions = remote_rows
                .into_iter()
                .filter(|r| {
                    r.state != RemotePhase::Closed
                        && r.expires_at > at
                        && (admin || r.user_id == current.user.id)
                })
                .map(LiveSession::from)
                .collect();
            let generation = unit
                .generation(&current.device.id)?
                .checked_add(1)
                .ok_or(Error::Conflict)?;
            Ok(serde_json::to_value(InventoryPage {
                hosts,
                sessions,
                next_after: next,
                users,
                next_generation: generation,
                server_unix_ms: now().timestamp_millis(),
            })?)
        })
    }
    pub fn grant_page_filter(
        &self,
        principal: &Principal,
        after: &str,
        host: Option<&str>,
        user: Option<&str>,
    ) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let rows: Vec<RemoteGrant> = select(
                unit,
                Selection::Grants {
                    after,
                    host,
                    owner: user,
                },
            )?;
            let next = if rows.len() > 50 {
                rows[49].id.clone()
            } else {
                String::new()
            };
            let users = labels(
                unit,
                Kind::User,
                rows.iter().take(50).map(|r| r.user_id.as_str()),
            )?;
            let at = now();
            let grants = rows
                .into_iter()
                .take(50)
                .map(|grant| GrantSummary {
                    active: never(grant.expires_at) || grant.expires_at > at,
                    grant,
                })
                .collect();
            Ok(serde_json::to_value(GrantPage {
                grants,
                users,
                next_after: next,
            })?)
        })
    }
    pub fn live_sessions(&self, principal: &Principal, after: &str, scope: &str) -> Result<Value> {
        let activated = match scope {
            "all" => None,
            "active" => Some(true),
            "pending" => Some(false),
            _ => return Err(Error::Invalid("invalid_remote_scope")),
        };
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let mut rows: Vec<RemoteSession> = select(
                unit,
                Selection::LivePage {
                    after,
                    activated,
                    now_ms: now().timestamp_millis(),
                },
            )?;
            let next_after = if rows.len() > 50 {
                rows.truncate(50);
                rows[49].host_id.clone()
            } else {
                String::new()
            };
            Ok(serde_json::to_value(RemoteLivePage {
                users: labels(unit, Kind::User, rows.iter().map(|r| r.user_id.as_str()))?,
                hosts: labels(unit, Kind::Host, rows.iter().map(|r| r.host_id.as_str()))?,
                sessions: rows.into_iter().map(LiveSession::from).collect(),
                next_after,
            })?)
        })
    }

    pub fn history(&self, principal: &Principal, before: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let since = (now() - Duration::hours(24)).to_rfc3339();
            let rows: Vec<RemoteSession> = select(
                unit,
                Selection::History {
                    before,
                    since: &since,
                },
            )?;
            let next = if rows.len() > 50 {
                format!("{}|{}", rows[49].created_at.to_rfc3339(), rows[49].id)
            } else {
                String::new()
            };
            let users = labels(
                unit,
                Kind::User,
                rows.iter().take(50).map(|r| r.user_id.as_str()),
            )?;
            let hosts = labels(
                unit,
                Kind::Host,
                rows.iter().take(50).map(|r| r.host_id.as_str()),
            )?;
            let sessions = rows
                .into_iter()
                .take(50)
                .map(|mut r| HistorySession {
                    close_reason: std::mem::take(&mut r.close_reason),
                    closed_at: r.closed_at,
                    access: r.into(),
                })
                .collect();
            Ok(serde_json::to_value(RemoteHistory {
                sessions,
                next_before: next,
                users,
                hosts,
            })?)
        })
    }
}
