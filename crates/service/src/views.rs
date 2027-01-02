//! Public API projections. Never serialize credentials, host tickets or transport keys here.
use chrono::{DateTime, Utc};
use netgo_domain::{
    AuditEntry, HostSummary, RemoteApproval, RemoteGrant, RemotePhase, RemoteSession, Resource,
    ServerConfig, User, never, now,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteUserRequest {
    pub edit_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteByToken {
    pub edit_token: String,
}

#[derive(Serialize)]
pub struct AuditPage {
    pub events: Vec<AuditEntry>,
    pub next_before: i64,
}

#[derive(Serialize, Deserialize)]
pub struct AdminDeviceRow {
    pub id: String,
    pub owner: String,
    pub ip: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct AdminDevicePage {
    pub devices: Vec<AdminDeviceRow>,
    pub next_after: String,
}

#[derive(Serialize, Deserialize)]
pub struct AdminSessionRow {
    pub id: String,
    pub device_id: String,
    pub owner: String,
    pub ip: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct AdminSessionPage {
    pub sessions: Vec<AdminSessionRow>,
    pub next_after: String,
}

#[derive(Serialize, Deserialize)]
pub struct UserChoice {
    pub id: String,
    pub alias: String,
    pub name: String,
}

#[derive(Serialize)]
pub struct UserChoices {
    pub users: Vec<UserChoice>,
    pub next_after: String,
}

#[derive(Serialize, Deserialize)]
pub struct ResourceChoice {
    pub id: String,
    pub name: String,
    pub cidr: String,
    pub enabled: bool,
}

#[derive(Serialize)]
pub struct ResourceChoices {
    pub resources: Vec<ResourceChoice>,
    pub next_after: String,
}

#[derive(Serialize)]
pub struct PolicyImpact {
    pub accounts: u64,
    pub leases: u64,
    pub sessions: u64,
    pub at: DateTime<Utc>,
}

/// Returned with HTTP 202 only when a committed edit still needs delivery.
#[derive(Serialize)]
pub struct PendingChange {
    pub pending_revision: u64,
    pub result: serde_json::Value,
}

#[derive(Serialize)]
pub struct SessionAccess {
    pub id: String,
    pub user_id: String,
    pub controller_id: String,
    pub host_id: String,
    pub requested_capabilities: u32,
    pub policy_capabilities: u32,
    pub capabilities: u32,
    pub created_at: DateTime<Utc>,
    pub activated_at: Option<DateTime<Utc>>,
    pub require_consent: bool,
    pub approval: Option<RemoteApproval>,
}

impl From<RemoteSession> for SessionAccess {
    fn from(row: RemoteSession) -> Self {
        Self {
            capabilities: row.effective_capabilities(),
            id: row.id,
            user_id: row.user_id,
            controller_id: row.controller_id,
            host_id: row.host_id,
            requested_capabilities: row.requested_capabilities,
            policy_capabilities: row.policy_capabilities,
            created_at: row.created_at,
            activated_at: (!never(row.activated_at)).then_some(row.activated_at),
            require_consent: row.require_consent,
            approval: row.approval,
        }
    }
}

#[derive(Serialize)]
pub struct LiveSession {
    #[serde(flatten)]
    pub access: SessionAccess,
    pub grant_id: String,
    pub policy_revision: u64,
    pub state: RemotePhase,
}

impl From<RemoteSession> for LiveSession {
    fn from(mut row: RemoteSession) -> Self {
        Self {
            grant_id: std::mem::take(&mut row.grant_id),
            policy_revision: row.policy_revision,
            state: row.state,
            access: row.into(),
        }
    }
}

#[derive(Serialize)]
pub struct RemoteLivePage {
    pub sessions: Vec<LiveSession>,
    pub next_after: String,
    pub users: BTreeMap<String, String>,
    pub hosts: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct HistorySession {
    #[serde(flatten)]
    pub access: SessionAccess,
    pub close_reason: String,
    pub closed_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct InventoryPage {
    pub hosts: Vec<HostSummary>,
    pub sessions: Vec<LiveSession>,
    pub next_after: String,
    pub server_unix_ms: i64,
}

#[derive(Serialize)]
pub struct GrantSummary {
    #[serde(flatten)]
    pub grant: RemoteGrant,
    pub active: bool,
}

#[derive(Serialize)]
pub struct GrantPage {
    pub grants: Vec<GrantSummary>,
    pub users: BTreeMap<String, String>,
    pub next_after: String,
}

#[derive(Serialize)]
pub struct RemoteHistory {
    pub sessions: Vec<HistorySession>,
    pub next_before: String,
    pub users: BTreeMap<String, String>,
    pub hosts: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct AdminSummary {
    pub counts: BTreeMap<String, u64>,
    pub revision: u64,
    pub observed_revision: Option<u64>,
    pub gateway_recovering: bool,
    pub last_error: String,
    pub runtime: RuntimeReport,
}

#[derive(Serialize)]
pub struct Check {
    pub name: String,
    pub status: String,
}

#[derive(Serialize)]
pub struct Alert {
    pub code: String,
    pub severity: String,
    pub message: String,
}

#[derive(Clone, Serialize)]
pub struct HostResources {
    pub process_cpu_seconds: Option<f64>,
    pub process_rss_bytes: Option<u64>,
    pub process_max_rss_bytes: Option<u64>,
    pub database_disk_available_bytes: Option<u64>,
    pub database_disk_total_bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct RuntimeReport {
    pub generated_at: DateTime<Utc>,
    pub sampled_at: DateTime<Utc>,
    pub version: String,
    pub site_id: String,
    pub config_revision: u64,
    pub status: String,
    pub checks: Vec<Check>,
    pub alerts: Vec<Alert>,
    pub requests: u64,
    pub request_errors: u64,
    pub authentication_failures_last_minute: usize,
    pub uptime_seconds: u64,
    pub active_requests: u64,
    pub host_resources: HostResources,
}

#[derive(Serialize)]
pub struct AdminUser {
    pub id: String,
    pub alias: String,
    pub email: String,
    pub name: String,
    pub role: String,
    pub status: String,
    pub disabled: bool,
    pub expires_at: DateTime<Utc>,
    pub max_devices: u32,
    pub max_sessions: u32,
    pub max_remote_sessions: u32,
    pub resources: Vec<String>,
    pub edit_revision: u64,
}

impl From<User> for AdminUser {
    fn from(user: User) -> Self {
        Self {
            status: user.status(now()).into(),
            id: user.id,
            alias: user.alias,
            email: user.email,
            name: user.name,
            role: user.role,
            disabled: user.disabled,
            expires_at: user.expires_at,
            max_devices: user.max_devices,
            max_sessions: user.max_sessions,
            max_remote_sessions: user.max_remote_sessions,
            resources: user.resources,
            edit_revision: user.edit_revision,
        }
    }
}

#[derive(Serialize)]
pub struct AdminCreated {
    pub user: AdminUser,
    pub initial_password: String,
}

#[derive(Serialize)]
pub struct Access {
    pub site_name: String,
    pub origin: String,
    pub gateway_ip: String,
    pub relay_addresses: Vec<String>,
    pub overlay_cidr: String,
    pub lan_interface: String,
    pub local_cidrs: Vec<String>,
    pub internet_enabled: bool,
    pub gateway: String,
    pub dns: Vec<String>,
    pub fake_ip_cidr: Option<String>,
}

impl From<&ServerConfig> for Access {
    fn from(config: &ServerConfig) -> Self {
        Self {
            site_name: config.site.name.clone(),
            origin: config.site.origin.clone(),
            gateway_ip: config.site.gateway_ip.clone(),
            relay_addresses: config
                .site
                .relays
                .iter()
                .map(|r| r.address.to_string())
                .collect(),
            overlay_cidr: config.overlay_cidr.to_string(),
            lan_interface: config.lan_interface.clone(),
            local_cidrs: config.local_cidrs.iter().map(ToString::to_string).collect(),
            internet_enabled: config.bypass.enabled,
            gateway: config.bypass.gateway.clone(),
            dns: config.bypass.dns.clone(),
            fake_ip_cidr: config.bypass.fake_ip_cidr.clone(),
        }
    }
}

#[derive(Default, Serialize)]
pub struct AdminPageState {
    pub users: BTreeMap<String, AdminUser>,
    pub resources: BTreeMap<String, Resource>,
    pub resource_names: BTreeMap<String, String>,
    pub next_after: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Access>,
}
