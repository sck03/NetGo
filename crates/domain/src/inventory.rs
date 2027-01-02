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

#[derive(Debug, Serialize, Deserialize)]
pub struct RemoteHostPage {
    pub hosts: Vec<HostSummary>,
    pub next_after: String,
}

pub const HOST_PAGE_SIZE: usize = 50;
pub const MAX_REMOTE_ID_BYTES: usize = 128;

fn valid_remote_id(id: &str) -> bool {
    (1..=MAX_REMOTE_ID_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

pub const MAX_HOST_SEARCH_CHARS: usize = 64;

fn valid_host_search(encoded: &str) -> bool {
    if encoded.len() > MAX_HOST_SEARCH_CHARS * 12
        || !encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~*+%".contains(&b))
        || !encoded.split('%').skip(1).all(|part| {
            part.as_bytes()
                .get(..2)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return false;
    }
    // Decode with the same form semantics used by the HTTP boundary.
    let Some((value, _)) = url::form_urlencoded::parse(encoded.as_bytes()).next() else {
        return false;
    };
    !value.trim().is_empty()
        && value.chars().count() <= MAX_HOST_SEARCH_CHARS
        && !value.contains('\u{fffd}')
        && !value.chars().any(char::is_control)
}

fn valid_inventory_query(query: &str) -> bool {
    if let Some(q) = query.strip_prefix("q=") {
        return valid_host_search(q);
    }
    let Some(after) = query.strip_prefix("after=") else {
        return false;
    };
    match after.split_once("&q=") {
        None => valid_remote_id(after),
        Some((id, q)) => valid_remote_id(id) && valid_host_search(q),
    }
}

/// Validate the raw request target before query decoding can merge duplicate keys.
pub fn remote_allowed(method: &str, target: &str) -> bool {
    let Some(path) = target.strip_prefix("/netgo/v5/remote") else {
        return false;
    };
    match (method, path) {
        ("GET", "") | ("PUT" | "DELETE", "/host") | ("POST", "/host/heartbeat" | "/sessions") => {
            return true;
        }
        ("GET", query) if query.starts_with('?') => {
            return valid_inventory_query(&query[1..]);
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
    /// All platform adapters submit the original search and cursor. Only the
    /// Rust client constructs the canonical signed request target.
    pub fn request_path(after: &str, search: &str) -> crate::Result<String> {
        if !after.is_empty() && !valid_remote_id(after) {
            return Err(crate::Error::Invalid("remote_invalid_page"));
        }
        Self::path(after, search).ok_or(crate::Error::Invalid("remote_invalid_search"))
    }

    /// Canonical order matches remote_allowed and the signed HTTP request target.
    fn path(after: &str, search: &str) -> Option<String> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if !after.is_empty() {
            query.append_pair("after", after);
        }
        let search = search.trim();
        if !search.is_empty() {
            query.append_pair("q", search);
        }
        let query = query.finish();
        if query.is_empty() {
            Some("/netgo/v5/remote".into())
        } else {
            valid_inventory_query(&query).then(|| format!("/netgo/v5/remote?{query}"))
        }
    }

    pub fn valid_after(&self, after: &str) -> bool {
        self.hosts.len() <= HOST_PAGE_SIZE
            && (after.is_empty() || valid_remote_id(after))
            && self.hosts.iter().all(|host| valid_remote_id(&host.id))
            && (self.next_after.is_empty()
                || (valid_remote_id(&self.next_after) && self.next_after.as_str() > after))
    }

    /// Keep revocations as changes until the receiving list has applied them.
    pub fn checked(value: serde_json::Value, after: &str) -> crate::Result<Self> {
        let invalid = || crate::Error::Invalid("remote_invalid_page");
        let page: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        if !page.valid_after(after) {
            return Err(invalid());
        }
        let mut hosts = Vec::with_capacity(page.hosts.len());
        let next_after = page.apply(&mut hosts, true);
        Ok(Self { hosts, next_after })
    }

    /// A repeated id replaces the prior grant, including when view was revoked.
    pub fn merge_into(self, hosts: &mut Vec<HostSummary>) -> String {
        let next = self.apply(hosts, false);
        hosts.retain(|host| host.capabilities & CAP_VIEW != 0);
        next
    }

    fn apply(self, hosts: &mut Vec<HostSummary>, keep_revoked: bool) -> String {
        let mut positions: std::collections::HashMap<_, _> = hosts
            .iter()
            .enumerate()
            .map(|(index, host)| (host.id.clone(), index))
            .collect();
        for host in self.hosts {
            if let Some(&index) = positions.get(&host.id) {
                hosts[index] = host;
            } else if keep_revoked || host.capabilities & CAP_VIEW != 0 {
                positions.insert(host.id.clone(), hosts.len());
                hosts.push(host);
            }
        }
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
    fn inventory_search_uses_canonical_escaped_targets() {
        for search in ["a\nb", "a\u{fffd}", &"南".repeat(MAX_HOST_SEARCH_CHARS + 1)] {
            assert_eq!(
                RemoteHostPage::request_path("", search)
                    .unwrap_err()
                    .to_string(),
                "remote_invalid_search"
            );
        }
        assert_eq!(
            RemoteHostPage::request_path("?", "ok")
                .unwrap_err()
                .to_string(),
            "remote_invalid_page"
        );
        assert_eq!(RemoteHostPage::path("", "  ").unwrap(), "/netgo/v5/remote");
        let path = RemoteHostPage::path("cursor-1", " 甲 &+% ").unwrap();
        assert_eq!(
            path,
            "/netgo/v5/remote?after=cursor-1&q=%E7%94%B2+%26%2B%25"
        );
        assert!(remote_allowed("GET", &path));
        assert!(RemoteHostPage::path("a&b", "ok").is_none());
        assert!(RemoteHostPage::path("", &"🏠".repeat(64)).is_some());
        assert!(RemoteHostPage::path("", &"🏠".repeat(65)).is_none());
    }

    #[test]
    fn checked_pages_keep_the_last_grant_and_reject_malformed_input() {
        use serde_json::{Value, json};
        let mut data: Value = serde_json::from_str(include_str!(
            "../../../tests/contracts/remote-inventory.json"
        ))
        .unwrap();
        let mut revoked = data["hosts"][0].clone();
        revoked["capabilities"] = json!(0);
        data["hosts"].as_array_mut().unwrap().push(revoked.clone());
        let page = RemoteHostPage::checked(data.clone(), "a").unwrap();
        assert_eq!(page.hosts.len(), 5);
        assert_eq!(page.hosts[0].capabilities, 0);
        assert!(RemoteHostPage::checked(data.clone(), "f").is_err());
        for invalid in [json!(true), json!(1.0), json!(-1), json!(4294967296u64)] {
            data["hosts"][0]["capabilities"] = invalid;
            assert!(RemoteHostPage::checked(data.clone(), "").is_err());
        }
        data["hosts"] = json!(vec![revoked; HOST_PAGE_SIZE + 1]);
        assert!(RemoteHostPage::checked(data, "").is_err());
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
