use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub fn now() -> DateTime<Utc> {
    Utc::now()
}
pub fn zero_time() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("0001-01-01T00:00:00Z")
        .expect("constant date")
        .with_timezone(&Utc)
}
pub fn never(value: DateTime<Utc>) -> bool {
    value == zero_time()
}

#[derive(Debug, Serialize)]
pub struct AuditEntry {
    pub sequence: i64,
    pub at: String,
    pub actor: String,
    pub action: String,
    pub object: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub alias: String,
    pub email: String,
    pub name: String,
    pub role: String,
    pub disabled: bool,
    #[serde(default = "zero_time")]
    pub expires_at: DateTime<Utc>,
    pub max_devices: u32,
    pub max_sessions: u32,
    pub max_remote_sessions: u32,
    pub resources: Vec<String>,
    pub auth_revision: u64,
    pub edit_revision: u64,
}
impl User {
    pub fn active(&self, at: DateTime<Utc>) -> bool {
        self.status(at) == "active"
    }
    pub fn status(&self, at: DateTime<Utc>) -> &'static str {
        if self.disabled {
            "disabled"
        } else if !never(self.expires_at) && at >= self.expires_at {
            "expired"
        } else {
            "active"
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.alias.is_empty()
            || self.alias.len() > 64
            || !self
                .alias
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            || self.name.len() > 256
            || self.email.len() > 256
            || !["admin", "user"].contains(&self.role.as_str())
            || !(1..=100).contains(&self.max_devices)
            || !(1..=100).contains(&self.max_sessions)
            || self.max_remote_sessions > 100
        {
            return Err(Error::Invalid("invalid_user"));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct LoginUser {
    pub id: String,
    pub name: String,
    pub role: String,
}

#[derive(Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub user: LoginUser,
    pub device_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Resource {
    pub edit_token: String,
    pub id: String,
    pub name: String,
    pub cidr: String,
    pub protocol: String,
    pub ports: Vec<u16>,
    pub enabled: bool,
}
impl Resource {
    pub fn normalize(&mut self) {
        self.ports.sort_unstable();
        self.ports.dedup();
    }
    pub fn same_access(&self, other: &Self) -> bool {
        self.id == other.id
            && self.cidr == other.cidr
            && self.protocol == other.protocol
            && self.ports == other.ports
            && self.enabled == other.enabled
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub user_id: String,
    pub public_key: String,
    pub wireguard_key: String,
    pub client_type: String,
    pub peer_id: String,
    pub ip: String,
    /// Issued by the site in the reservation transaction, independent of history retention.
    pub remote_generation: u64,
    pub created_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lease {
    pub id: String,
    pub user_id: String,
    pub device_id: String,
    pub peer_id: String,
    pub ip: String,
    pub generation: u64,
    pub expires_at: DateTime<Utc>,
    pub resources: Vec<Resource>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Credential {
    pub user_id: String,
    pub device_id: String,
    pub expires_at: DateTime<Utc>,
    pub auth_revision: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub boot: String,
    pub transport_key: String,
    pub enabled: bool,
    pub capabilities: u32,
    pub require_consent: bool,
    pub port: u16,
    pub revision: u64,
    pub last_seen: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteGrant {
    pub edit_token: String,
    pub id: String,
    pub user_id: String,
    pub host_id: String,
    pub capabilities: u32,
    #[serde(default = "zero_time")]
    pub expires_at: DateTime<Utc>,
    pub revision: u64,
}
/// Only the sharing device may advance a verified request to Active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePhase {
    Issued,
    Confirming,
    Active,
    Closed,
}

/// The decision actually made by the host, independent of the policy floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteApproval {
    Manual,
    Automatic,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteActivation {
    pub approval: RemoteApproval,
    pub boot: String,
    pub sequence: u64,
    pub capabilities: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteSession {
    pub id: String,
    pub user_id: String,
    pub controller_id: String,
    pub host_id: String,
    pub host_boot: String,
    pub grant_id: String,
    pub binding: String,
    pub generation: u64,
    pub policy_revision: u64,
    pub sequence: u64,
    pub requested_capabilities: u32,
    pub policy_capabilities: u32,
    /// Ticket ceiling while pending, actual approved permissions after activation.
    pub capabilities: u32,
    pub require_consent: bool,
    pub approval: Option<RemoteApproval>,
    pub created_at: DateTime<Utc>,
    pub activated_at: DateTime<Utc>,
    pub closed_at: DateTime<Utc>,
    pub close_reason: String,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub state: RemotePhase,
    pub controller_lease: String,
    pub host_lease: String,
    #[serde(default)]
    pub controller_auth: String,
}
impl RemoteSession {
    pub fn effective_capabilities(&self) -> u32 {
        if never(self.activated_at) {
            0
        } else {
            self.capabilities
        }
    }

    pub fn activate(&mut self, approval: RemoteActivation, at: DateTime<Utc>) -> Result<()> {
        if self.state != RemotePhase::Confirming
            || (self.require_consent && approval.approval != RemoteApproval::Manual)
            || approval.boot != self.host_boot
            || approval.sequence != self.sequence
            || self.expires_at <= at
            || !crate::capabilities_valid(approval.capabilities)
            || approval.capabilities & !self.capabilities != 0
        {
            return Err(Error::Forbidden);
        }
        self.capabilities = approval.capabilities;
        self.approval = Some(approval.approval);
        self.activated_at = at;
        self.state = RemotePhase::Active;
        Ok(())
    }

    pub fn close(&mut self, at: DateTime<Utc>, reason: &str) -> bool {
        if self.state == RemotePhase::Closed {
            return false;
        }
        self.state = RemotePhase::Closed;
        self.closed_at = at;
        self.close_reason = reason.into();
        self.controller_auth.clear();
        true
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Authorization {
    pub session: RemoteSession,
    pub controller_label: String,
    pub ticket: String,
    pub site_key: String,
    pub host_key: String,
    pub controller_key: String,
    pub endpoint: String,
    pub server_unix_ms: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub user_id: String,
    pub device_id: String,
    pub public_key: String,
    pub ip: String,
    pub endpoints: Vec<String>,
    pub last_seen: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteRoute {
    pub id: String,
    pub controller_ip: String,
    pub host_ip: String,
    pub port: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayClaims {
    pub site_id: String,
    pub device_id: String,
    pub nonce: String,
    pub issued_ms: i64,
    pub expires_ms: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayToken {
    pub claims: RelayClaims,
    pub signature: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseRenewal {
    pub generation: u64,
    pub endpoints: Option<Vec<String>>,
    pub topology_id: String,
    pub renew_relay: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkTopology {
    pub peers: Vec<crate::TunnelPeer>,
    pub remote_routes: Vec<RemoteRoute>,
    pub overlay_cidr: ipnet::Ipv4Net,
    pub gateway: String,
    pub relays: Vec<crate::RelayEndpoint>,
    pub dns: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NetworkPlan {
    pub lease: Lease,
    pub revision: u64,
    pub server_unix_ms: i64,
    pub topology_id: String,
    /// Omitted when the caller already holds this exact topology.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topology: Option<NetworkTopology>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay_ticket: Option<RelayToken>,
}
