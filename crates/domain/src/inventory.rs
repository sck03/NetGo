use crate::{CAP_VIEW, Host, RemoteGrant};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostStatus {
    Disabled,
    Offline,
    VpnDisconnected,
    Busy,
    Ready,
}

impl HostStatus {
    pub fn at(host: &Host, at: DateTime<Utc>, has_lease: bool, busy: bool) -> Self {
        if !host.enabled {
            Self::Disabled
        } else if host.last_seen + chrono::Duration::seconds(15) <= at {
            Self::Offline
        } else if !has_lease {
            Self::VpnDisconnected
        } else if busy {
            Self::Busy
        } else {
            Self::Ready
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HostSummary {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub capabilities: u32,
    pub require_consent: bool,
    pub status: HostStatus,
    pub desktop_scope: String,
    pub revision: u64,
    pub last_seen: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect_error: Option<String>,
}
impl HostSummary {
    pub fn new(
        host: Host,
        status: HostStatus,
        grant: Option<RemoteGrant>,
        controller: &str,
        limit: u32,
        active: u32,
    ) -> Self {
        let capabilities = grant
            .as_ref()
            .map_or(host.capabilities, |g| host.capabilities & g.capabilities);
        let connect_error = grant.as_ref().map(|_| {
            if status != HostStatus::Ready {
                ""
            } else if controller == host.id || capabilities & CAP_VIEW == 0 {
                "remote_view_forbidden"
            } else if limit == 0 {
                "remote_access_disabled"
            } else if active >= limit {
                "remote_session_limit"
            } else {
                ""
            }
        });
        Self {
            id: host.id,
            name: host.name,
            platform: host.platform,
            capabilities,
            require_consent: host.require_consent,
            status,
            desktop_scope: "logged_in_user".into(),
            revision: host.revision,
            last_seen: host.last_seen,
            grant_revision: grant.as_ref().map(|g| g.revision),
            expires_at: grant.map(|g| g.expires_at),
            connect_error: connect_error.map(String::from),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct RemoteHostPage {
    pub hosts: Vec<HostSummary>,
    pub next_after: String,
}

fn valid_remote_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// Validate the raw request target before query decoding can merge duplicate keys.
pub fn remote_allowed(method: &str, target: &str) -> bool {
    let Some(path) = target.strip_prefix("/netgo/v3/remote") else {
        return false;
    };
    match (method, path) {
        ("GET", "") | ("PUT" | "DELETE", "/host") | ("POST", "/host/heartbeat" | "/sessions") => {
            return true;
        }
        ("GET", query) if query.starts_with('?') => {
            return query
                .strip_prefix("?after=")
                .or_else(|| query.strip_prefix("?host_id="))
                .is_some_and(valid_remote_id);
        }
        _ => {}
    }
    let Some(path) = path.strip_prefix("/sessions/") else {
        return false;
    };
    let (id, action) = path
        .split_once('/')
        .map_or((path, None), |(id, action)| (id, Some(action)));
    id.len() == 22
        && valid_remote_id(id)
        && matches!(
            (method, action),
            ("GET" | "DELETE", None) | ("POST", Some("consume" | "activate" | "renew"))
        )
}

impl RemoteHostPage {
    pub fn valid_after(&self, after: &str) -> bool {
        self.hosts.len() <= 50
            && (after.is_empty() || valid_remote_id(after))
            && self.hosts.iter().all(|host| valid_remote_id(&host.id))
            && (self.next_after.is_empty()
                || (valid_remote_id(&self.next_after) && self.next_after.as_str() > after))
    }

    /// A repeated id replaces the prior grant, including when view was revoked.
    pub fn merge_into(self, hosts: &mut Vec<HostSummary>) -> String {
        let mut positions: std::collections::HashMap<_, _> = hosts
            .iter()
            .enumerate()
            .map(|(index, host)| (host.id.clone(), index))
            .collect();
        for host in self.hosts {
            if let Some(&index) = positions.get(&host.id) {
                hosts[index] = host;
            } else if host.capabilities & CAP_VIEW != 0 {
                positions.insert(host.id.clone(), hosts.len());
                hosts.push(host);
            }
        }
        hosts.retain(|host| host.capabilities & CAP_VIEW != 0);
        self.next_after
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_and_service_remote_routes_match() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/contracts/connection.json")).unwrap();
        for case in cases["paths"].as_array().unwrap() {
            assert_eq!(
                remote_allowed(
                    case["method"].as_str().unwrap(),
                    case["path"].as_str().unwrap()
                ),
                case["allow"].as_bool().unwrap(),
                "{case}"
            );
        }
    }

    #[test]
    fn inventory_merges_updates_and_removes_revoked_grants() {
        let fixture = || {
            serde_json::from_str::<RemoteHostPage>(include_str!(
                "../../../tests/contracts/remote-inventory.json"
            ))
            .unwrap()
        };
        let mut hosts = Vec::new();
        let first = fixture();
        assert!(first.valid_after(""));
        let after = first.merge_into(&mut hosts);
        assert_eq!(hosts.len(), 4);
        let mut page = fixture();
        assert!(!page.valid_after(&after));
        page.next_after.clear();
        page.hosts[0].capabilities = 0;
        page.hosts[1].status = HostStatus::Ready;
        assert!(page.valid_after(&after));
        assert_eq!(page.merge_into(&mut hosts), "");
        assert_eq!(
            hosts.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            ["c", "d", "f"]
        );
        assert_eq!(hosts[0].status, HostStatus::Ready);
    }
}
