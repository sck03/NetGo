//! Site remote authorization. Media and socket ownership remain in the client runtime.
use crate::{Principal, Service};
use chrono::Duration;
use netgo_domain::{crypto, ticket, *};
use netgo_store::{Kind, UnitOfWork, get, list, put, transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteRequest {
    pub host_id: String,
    pub generation: u64,
    pub capabilities: u32,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Possession {
    pub challenge: String,
    pub channel: String,
    pub signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantInput {
    pub user_id: String,
    pub host_id: String,
    pub capabilities: u32,
    pub edit_token: String,
    #[serde(default = "zero_time")]
    pub expires_at: chrono::DateTime<chrono::Utc>,
}
impl Service {
    fn active_lease(unit: &dyn UnitOfWork, device: &Device) -> Result<Lease> {
        list::<Lease>(unit, Kind::Lease, Some(&device.user_id), "", 101)?
            .into_iter()
            .find(|l| {
                l.device_id == device.id
                    && l.expires_at > now()
                    && l.peer_id == device.peer_id
                    && l.ip == device.ip
            })
            .ok_or(Error::Unavailable("remote_host_unavailable"))
    }
    fn peer_current(unit: &dyn UnitOfWork, device: &Device) -> Result<()> {
        let peer: Peer = get(unit, Kind::Peer, &device.peer_id)?;
        if peer.device_id != device.id
            || peer.user_id != device.user_id
            || peer.public_key != device.wireguard_key
            || peer.ip != device.ip
            || peer.last_seen + Duration::seconds(15) <= now()
        {
            return Err(Error::Unavailable("remote_host_unavailable"));
        }
        Ok(())
    }
    pub(crate) fn close_remote_matching(
        &self,
        unit: &mut dyn UnitOfWork,
        predicate: impl Fn(&RemoteSession) -> bool,
        reason: &str,
    ) -> Result<()> {
        for mut remote in list::<RemoteSession>(unit, Kind::Remote, None, "", 100_000)? {
            if predicate(&remote) && remote.close(now(), reason) {
                put(unit, Kind::Remote, &remote.id, &remote)?;
                Self::audit(unit, "system", "remote.session.close", &remote.id)?;
            }
        }
        Ok(())
    }
    pub fn register_host(&self, principal: &Principal, mut host: Host) -> Result<Value> {
        if host.id != principal.device.id
            || host.name.trim().is_empty()
            || host.name.len() > 128
            || host.port < 1024
            || !["windows", "linux", "macos"].contains(&host.platform.as_str())
            || !capabilities_valid(host.capabilities)
        {
            return Err(Error::Invalid("invalid_remote_host"));
        }
        crypto::fixed::<16>(&host.boot)?;
        crypto::fixed::<32>(&host.transport_key)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            if current.device.client_type == "admin" {
                return Err(Error::Forbidden);
            }
            Self::active_lease(unit, &current.device)?;
            host.revision = unit
                .get(Kind::Host, &host.id)?
                .and_then(|v| v["revision"].as_u64())
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(Error::Conflict)?;
            host.last_seen = now();
            self.close_remote_matching(unit, |r| r.host_id == host.id, "host_changed")?;
            put(unit, Kind::Host, &host.id, &host)?;
            Self::audit(unit, &current.user.id, "remote.host.register", &host.id)?;
            self.apply_policy(unit)?;
            Ok(serde_json::to_value(host)?)
        })
    }
    pub fn heartbeat_host(&self, principal: &Principal, id: &str, boot: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut host: Host = get(unit, Kind::Host, id)?;
            if id != current.device.id || host.boot != boot {
                return Err(Error::Forbidden);
            }
            Self::active_lease(unit, &current.device)?;
            host.last_seen = now();
            put(unit, Kind::Host, id, &host)?;
            Ok(json!({"heartbeat":true,"server_unix_ms":now().timestamp_millis()}))
        })
    }
    pub fn save_grant(&self, principal: &Principal, input: GrantInput) -> Result<Value> {
        if !capabilities_valid(input.capabilities)
            || (!never(input.expires_at) && input.expires_at <= now())
        {
            return Err(Error::Invalid("invalid_remote_grant"));
        }
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, true)?;
            let user: User = get(unit, Kind::User, &input.user_id)?;
            if !user.active(now()) {
                return Err(Error::Invalid("remote_user_inactive"));
            }
            let host: Host = get(unit, Kind::Host, &input.host_id)?;
            let id = crypto::hash(format!("{}:{}", input.user_id, input.host_id));
            let old: Option<RemoteGrant> = unit
                .get(Kind::Grant, &id)?
                .map(serde_json::from_value)
                .transpose()?;
            if old.as_ref().map(|v| v.edit_token.as_str()).unwrap_or("") != input.edit_token {
                return Err(Error::EditConflict);
            }
            if input.capabilities
                & !(host.capabilities | old.as_ref().map(|g| g.capabilities).unwrap_or(0))
                != 0
            {
                return Err(Error::Invalid("remote_capabilities_unavailable"));
            }
            if let Some(old) = &old {
                if old.capabilities == input.capabilities && old.expires_at == input.expires_at {
                    let mut value = serde_json::to_value(old)?;
                    value["active"] = true.into();
                    return Ok(value);
                }
            }
            let grant = RemoteGrant {
                id: id.clone(),
                user_id: input.user_id,
                host_id: input.host_id,
                capabilities: input.capabilities,
                expires_at: input.expires_at,
                edit_token: crypto::id(),
                revision: old
                    .map(|v| v.revision)
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or(Error::Conflict)?,
            };
            put(unit, Kind::Grant, &id, &grant)?;
            self.close_remote_matching(unit, |r| r.grant_id == id, "grant_changed")?;
            Self::audit(unit, &current.user.id, "remote.grant.put", &id)?;
            self.apply_policy(unit)?;
            let mut value = serde_json::to_value(grant)?;
            value["active"] = true.into();
            Ok(value)
        })
    }
    pub fn delete_grant(&self, principal: &Principal, id: &str, token: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, true)?;
            let grant: RemoteGrant = get(unit, Kind::Grant, id)?;
            if token.is_empty() || token != grant.edit_token {
                return Err(Error::EditConflict);
            }
            unit.delete(Kind::Grant, id)?;
            self.close_remote_matching(unit, |r| r.grant_id == id, "grant_removed")?;
            Self::audit(unit, &current.user.id, "remote.grant.delete", id)?;
            self.apply_policy(unit)?;
            Ok(json!({"deleted":true}))
        })
    }
    pub(crate) fn remote_valid(
        &self,
        unit: &dyn UnitOfWork,
        remote: &RemoteSession,
    ) -> Result<bool> {
        let check = || -> Result<bool> {
            if remote.state == "closed" || remote.expires_at <= now() || remote.issued_at > now() {
                return Ok(false);
            }
            let principal = Self::principal(unit, &remote.controller_auth, false)?;
            let host: Host = get(unit, Kind::Host, &remote.host_id)?;
            let host_device: Device = get(unit, Kind::Device, &host.id)?;
            let host_user: User = get(unit, Kind::User, &host_device.user_id)?;
            let grant: RemoteGrant = get(unit, Kind::Grant, &remote.grant_id)?;
            let controller_lease: Lease = get(unit, Kind::Lease, &remote.controller_lease)?;
            let host_lease: Lease = get(unit, Kind::Lease, &remote.host_lease)?;
            Ok(host.enabled
                && host.boot == remote.host_boot
                && host.last_seen + Duration::seconds(15) > now()
                && host_user.active(now())
                && grant.revision == remote.policy_revision
                && (never(grant.expires_at) || grant.expires_at > now())
                && remote.capabilities & !(grant.capabilities & host.capabilities) == 0
                && principal.device.id == remote.controller_id
                && controller_lease.device_id == principal.device.id
                && controller_lease.expires_at > now()
                && controller_lease.peer_id == principal.device.peer_id
                && controller_lease.ip == principal.device.ip
                && host_lease.device_id == host_device.id
                && host_lease.expires_at > now()
                && host_lease.peer_id == host_device.peer_id
                && host_lease.ip == host_device.ip)
        };
        match check() {
            Ok(value) => Ok(value),
            Err(Error::Unauthorized | Error::Forbidden | Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }
    fn remote_expiry(
        &self,
        principal: &Principal,
        host_user: &User,
        controller: &Lease,
        host: &Lease,
        grant: &RemoteGrant,
    ) -> chrono::DateTime<chrono::Utc> {
        let mut expires = (now() + Duration::seconds(30))
            .min(principal.credential.expires_at)
            .min(controller.expires_at)
            .min(host.expires_at);
        for time in [
            principal.user.expires_at,
            host_user.expires_at,
            grant.expires_at,
        ] {
            if !never(time) {
                expires = expires.min(time);
            }
        }
        expires
    }
    fn authorization(
        &self,
        unit: &dyn UnitOfWork,
        mut remote: RemoteSession,
    ) -> Result<Authorization> {
        let host: Host = get(unit, Kind::Host, &remote.host_id)?;
        let host_device: Device = get(unit, Kind::Device, &remote.host_id)?;
        let controller: Device = get(unit, Kind::Device, &remote.controller_id)?;
        let wire = ticket::sign(
            &self.signing_key,
            &ticket::Claims {
                binding: crypto::fixed(&remote.binding)?,
                session: crypto::fixed(&remote.id)?,
                generation: remote.generation,
                policy_revision: remote.policy_revision,
                sequence: remote.sequence,
                issued_ms: remote
                    .issued_at
                    .timestamp_millis()
                    .try_into()
                    .map_err(|_| Error::Forbidden)?,
                expires_ms: remote
                    .expires_at
                    .timestamp_millis()
                    .try_into()
                    .map_err(|_| Error::Forbidden)?,
                capabilities: remote.capabilities,
                consent: remote.require_consent,
            },
        )?;
        remote.controller_auth.clear();
        Ok(Authorization {
            session: remote,
            ticket: crypto::encode(&wire),
            site_key: crypto::encode(self.signing_key.verifying_key().as_bytes()),
            host_key: host.transport_key,
            controller_key: controller.public_key,
            endpoint: format!("{}:{}", host_device.ip, host.port),
            server_unix_ms: now().timestamp_millis(),
        })
    }
    pub fn acquire_remote(
        &self,
        principal: &Principal,
        request: RemoteRequest,
        key: &str,
    ) -> Result<Authorization> {
        if request.generation == 0
            || request.generation > i64::MAX as u64
            || !capabilities_valid(request.capabilities)
            || !(16..=128).contains(&key.len())
            || request.host_id == principal.device.id
        {
            return Err(Error::Invalid("invalid_remote_request"));
        }
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            Self::peer_current(unit, &current.device)?;
            let host: Host = get(unit, Kind::Host, &request.host_id)?;
            let host_device: Device = get(unit, Kind::Device, &host.id)?;
            let host_user: User = get(unit, Kind::User, &host_device.user_id)?;
            Self::peer_current(unit, &host_device)?;
            let controller_lease = Self::active_lease(unit, &current.device)?;
            let host_lease = Self::active_lease(unit, &host_device)?;
            let grant: RemoteGrant = get(
                unit,
                Kind::Grant,
                &crypto::hash(format!("{}:{}", current.user.id, host.id)),
            )?;
            if current.device.client_type == "admin"
                || !host_user.active(now())
                || !host.enabled
                || host.last_seen + Duration::seconds(15) <= now()
                || (!never(grant.expires_at) && grant.expires_at <= now())
                || request.capabilities & !(grant.capabilities & host.capabilities) != 0
            {
                return Err(Error::Forbidden);
            }
            let fingerprint = crypto::hash(format!(
                "{}:{}:{}:{}:{}",
                current.user.id,
                current.device.id,
                host.id,
                request.generation,
                request.capabilities
            ));
            let op_key = format!(
                "remote-op:{}",
                crypto::hash(format!("{}:{}:{key}", current.user.id, current.device.id))
            );
            if let Some(operation) = unit.get(Kind::Operation, &op_key)? {
                if operation["fingerprint"] != fingerprint {
                    return Err(Error::Conflict);
                }
                let remote: RemoteSession = get(
                    unit,
                    Kind::Remote,
                    operation["session_id"].as_str().ok_or(Error::Conflict)?,
                )?;
                if !self.remote_valid(unit, &remote)? {
                    return Err(Error::Conflict);
                }
                return self.authorization(unit, remote);
            }
            let remotes: Vec<RemoteSession> = list(unit, Kind::Remote, None, "", 65_537)?;
            if remotes.len() >= 65_536 {
                return Err(Error::Capacity("remote_capacity_exceeded"));
            }
            let latest = remotes
                .iter()
                .filter(|r| r.controller_id == current.device.id)
                .map(|r| r.generation)
                .max()
                .unwrap_or(0);
            if request.generation <= latest {
                return Err(Error::Conflict);
            }
            let mut active = 0;
            for mut remote in remotes {
                if remote.state == "closed" {
                    continue;
                }
                if !self.remote_valid(unit, &remote)? {
                    remote.close(now(), "authorization_expired");
                    put(unit, Kind::Remote, &remote.id, &remote)?;
                } else {
                    if remote.host_id == host.id {
                        return Err(Error::Unavailable("remote_host_busy"));
                    }
                    if remote.user_id == current.user.id {
                        active += 1;
                    }
                }
            }
            if current.user.max_remote_sessions == 0 {
                return Err(Error::Forbidden);
            }
            if active >= current.user.max_remote_sessions {
                return Err(Error::Capacity("remote_session_limit"));
            }
            let site_key = self.signing_key.verifying_key().to_bytes();
            let controller_key = crypto::fixed::<32>(&current.device.public_key)?;
            let host_key = crypto::fixed::<32>(&host.transport_key)?;
            let boot = crypto::fixed::<16>(&host.boot)?;
            let binding = ticket::binding(&[
                self.config.site.id.as_bytes(),
                &site_key,
                current.user.id.as_bytes(),
                current.device.id.as_bytes(),
                &controller_key,
                host.id.as_bytes(),
                &host_key,
                &boot,
            ])?;
            let remote = RemoteSession {
                id: crypto::encode(&crypto::random_bytes::<16>()),
                user_id: current.user.id.clone(),
                controller_id: current.device.id.clone(),
                host_id: host.id,
                host_boot: host.boot,
                grant_id: grant.id.clone(),
                binding: crypto::encode(&binding),
                generation: request.generation,
                policy_revision: grant.revision,
                sequence: 1,
                capabilities: request.capabilities,
                require_consent: host.require_consent,
                created_at: now(),
                activated_at: zero_time(),
                closed_at: zero_time(),
                close_reason: String::new(),
                issued_at: now(),
                expires_at: self.remote_expiry(
                    &current,
                    &host_user,
                    &controller_lease,
                    &host_lease,
                    &grant,
                ),
                state: "issued".into(),
                controller_lease: controller_lease.id,
                host_lease: host_lease.id,
                controller_auth: current.token_hash,
            };
            put(unit, Kind::Remote, &remote.id, &remote)?;
            unit.put(Kind::Operation, &op_key, &json!({"fingerprint":fingerprint,"session_id":remote.id,"user_id":current.user.id,"expires_at":now()+Duration::minutes(10)}))?;
            Self::audit(unit, &current.user.id, "remote.session.issue", &remote.id)?;
            self.apply_policy(unit)?;
            self.authorization(unit, remote)
        })
    }
    pub fn consume_remote(
        &self,
        principal: &Principal,
        id: &str,
        sequence: u64,
        boot: &str,
        proof: Possession,
    ) -> Result<Authorization> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut remote: RemoteSession = get(unit, Kind::Remote, id)?;
            if current.device.id != remote.host_id
                || remote.host_boot != boot
                || remote.sequence != sequence
                || remote.state != "issued"
                || !self.remote_valid(unit, &remote)?
            {
                return Err(Error::Forbidden);
            }
            let authorization = self.authorization(unit, remote.clone())?;
            let wire = crypto::decode(&authorization.ticket)?;
            let challenge = crypto::fixed::<32>(&proof.challenge)?;
            let channel = crypto::fixed::<32>(&proof.channel)?;
            let mut message = b"NetGo remote possession v1\0".to_vec();
            message.extend_from_slice(&hex_digest(&wire));
            message.extend_from_slice(&challenge);
            message.extend_from_slice(&channel);
            crypto::verify(&authorization.controller_key, &message, &proof.signature)?;
            remote.state = "active".into();
            remote.activated_at = now();
            put(unit, Kind::Remote, id, &remote)?;
            Self::audit(unit, &current.user.id, "remote.session.accept", id)?;
            self.authorization(unit, remote)
        })
    }
    pub fn inspect_remote(&self, principal: &Principal, id: &str) -> Result<Authorization> {
        transaction(self.repository.as_ref(), false, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let remote: RemoteSession = get(unit, Kind::Remote, id)?;
            if (remote.controller_id != current.device.id && remote.host_id != current.device.id)
                || !self.remote_valid(unit, &remote)?
            {
                return Err(Error::Forbidden);
            }
            self.authorization(unit, remote)
        })
    }
    pub fn renew_remote(
        &self,
        principal: &Principal,
        id: &str,
        sequence: u64,
    ) -> Result<Authorization> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut remote: RemoteSession = get(unit, Kind::Remote, id)?;
            if current.device.id != remote.controller_id
                || remote.state != "active"
                || !self.remote_valid(unit, &remote)?
            {
                return Err(Error::Forbidden);
            }
            if sequence != remote.sequence {
                return Err(Error::Conflict);
            }
            Self::peer_current(unit, &current.device)?;
            let host: Device = get(unit, Kind::Device, &remote.host_id)?;
            Self::peer_current(unit, &host)?;
            let host_user: User = get(unit, Kind::User, &host.user_id)?;
            let grant: RemoteGrant = get(unit, Kind::Grant, &remote.grant_id)?;
            let controller_lease: Lease = get(unit, Kind::Lease, &remote.controller_lease)?;
            let host_lease: Lease = get(unit, Kind::Lease, &remote.host_lease)?;
            remote.sequence = remote.sequence.checked_add(1).ok_or(Error::Conflict)?;
            remote.issued_at = now();
            remote.expires_at =
                self.remote_expiry(&current, &host_user, &controller_lease, &host_lease, &grant);
            put(unit, Kind::Remote, id, &remote)?;
            self.authorization(unit, remote)
        })
    }
    pub fn close_remote(&self, principal: &Principal, id: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut remote: RemoteSession = get(unit, Kind::Remote, id)?;
            let reason = if current.device.id == remote.controller_id {
                "controller_closed"
            } else if current.device.id == remote.host_id {
                "host_closed"
            } else if current.user.role == "admin" {
                "admin_stopped"
            } else {
                return Err(Error::Forbidden);
            };
            if remote.close(now(), reason) {
                put(unit, Kind::Remote, id, &remote)?;
                Self::audit(unit, &current.user.id, "remote.session.close", id)?;
                self.apply_policy(unit)?;
            }
            Ok(json!({"closed":true}))
        })
    }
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
            let grants: Vec<RemoteGrant> = list(
                unit,
                Kind::Grant,
                if admin { None } else { Some(&current.user.id) },
                "",
                100_000,
            )?;
            let remote_rows: Vec<RemoteSession> = list(unit, Kind::Remote, None, "", 100_000)?;
            let rows: Vec<Host> = list::<Host>(unit, Kind::Host, None, after, 100_000)?
                .into_iter()
                .filter(|host| {
                    host_id.is_none_or(|id| id == host.id)
                        && (q.is_empty()
                            || format!("{} {} {}", host.id, host.name, host.platform)
                                .to_lowercase()
                                .contains(&q.to_lowercase()))
                        && (admin
                            || grants.iter().any(|g| {
                                g.host_id == host.id
                                    && g.capabilities & CAP_VIEW != 0
                                    && (never(g.expires_at) || g.expires_at > now())
                            }))
                })
                .take(51)
                .collect();
            let next = if rows.len() > 50 {
                rows[49].id.clone()
            } else {
                String::new()
            };
            let mut hosts = Vec::new();
            let mut users = serde_json::Map::new();
            for host in rows.into_iter().take(50) {
                let device: Device = get(unit, Kind::Device, &host.id)?;
                let lease = Self::active_lease(unit, &device).ok();
                let status = if !host.enabled {
                    "disabled"
                } else if host.last_seen + Duration::seconds(15) <= now() {
                    "offline"
                } else if lease.is_none() {
                    "vpn_disconnected"
                } else if remote_rows
                    .iter()
                    .any(|r| r.host_id == host.id && r.state != "closed" && r.expires_at > now())
                {
                    "busy"
                } else {
                    "ready"
                };
                let mut value = json!({"id":host.id,"name":host.name,"platform":host.platform,"capabilities":host.capabilities,"require_consent":host.require_consent,
                    "status":status,"desktop_scope":"logged_in_user","revision":host.revision,"last_seen":host.last_seen});
                if !admin {
                    if let Some(grant) = grants.iter().find(|g| g.host_id == host.id) {
                        value["capabilities"] = (host.capabilities & grant.capabilities).into();
                        value["grant_revision"] = grant.revision.into();
                        value["expires_at"] = serde_json::to_value(grant.expires_at)?;
                    }
                    value["connect_error"] = if status == "ready" { "" } else { status }.into();
                }
                hosts.push(value);
                if let Ok(user) = get::<User>(unit, Kind::User, &device.user_id) {
                    users.insert(user.id, user.alias.into());
                }
            }
            let sessions: Vec<Value> = remote_rows.iter().filter(|r|r.state!="closed" && r.expires_at>now() && (admin || r.user_id==current.user.id)).map(|r|json!({"id":r.id,"user_id":r.user_id,"controller_id":r.controller_id,"host_id":r.host_id,"grant_id":r.grant_id,"policy_revision":r.policy_revision,"capabilities":r.capabilities,"state":r.state})).collect();
            let generation = remote_rows
                .iter()
                .filter(|r| r.controller_id == current.device.id)
                .map(|r| r.generation)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(Error::Conflict)?;
            Ok(
                json!({"hosts":hosts,"sessions":sessions,"next_after":next,"users":users,"next_generation":generation,"server_unix_ms":now().timestamp_millis()}),
            )
        })
    }
    pub fn grant_page(
        &self,
        principal: &Principal,
        after: &str,
        host: Option<&str>,
    ) -> Result<Value> {
        self.grant_page_filter(principal, after, host, None)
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
            let rows: Vec<RemoteGrant> =
                list::<RemoteGrant>(unit, Kind::Grant, user, after, 100_000)?
                    .into_iter()
                    .filter(|g| host.is_none_or(|id| id == g.host_id))
                    .take(51)
                    .collect();
            let next = if rows.len() > 50 {
                rows[49].id.clone()
            } else {
                String::new()
            };
            let mut users = serde_json::Map::new();
            let mut grants = Vec::new();
            for grant in rows.into_iter().take(50) {
                if let Ok(user) = get::<User>(unit, Kind::User, &grant.user_id) {
                    users.insert(user.id, user.alias.into());
                }
                let active = never(grant.expires_at) || grant.expires_at > now();
                let mut value = serde_json::to_value(grant)?;
                value["active"] = active.into();
                grants.push(value);
            }
            Ok(json!({"grants":grants,"users":users,"next_after":next}))
        })
    }
    pub fn history(&self, principal: &Principal, before: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let mut rows: Vec<RemoteSession> =
                list::<RemoteSession>(unit, Kind::Remote, None, "", 100_000)?
                    .into_iter()
                    .filter(|r| r.state == "closed" && r.closed_at + Duration::hours(24) > now())
                    .collect();
            rows.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
            rows.retain(|r| {
                before.is_empty()
                    || format!("{}|{}", r.created_at.to_rfc3339(), r.id).as_str() < before
            });
            let next = if rows.len() > 50 {
                format!("{}|{}", rows[49].created_at.to_rfc3339(), rows[49].id)
            } else {
                String::new()
            };
            let mut users = serde_json::Map::new();
            let mut hosts = serde_json::Map::new();
            for row in rows.iter().take(50) {
                if let Ok(user) = get::<User>(unit, Kind::User, &row.user_id) {
                    users.insert(user.id, user.alias.into());
                }
                if let Ok(host) = get::<Host>(unit, Kind::Host, &row.host_id) {
                    hosts.insert(host.id, host.name.into());
                }
            }
            let sessions: Vec<_> = rows.into_iter().take(50).map(|r|json!({"id":r.id,"user_id":r.user_id,"controller_id":r.controller_id,"host_id":r.host_id,"capabilities":r.capabilities,
                "close_reason":r.close_reason,"created_at":r.created_at,"activated_at":r.activated_at,"closed_at":r.closed_at})).collect();
            Ok(json!({"sessions":sessions,"next_before":next,"users":users,"hosts":hosts}))
        })
    }
}
fn hex_digest(bytes: &[u8]) -> [u8; 32] {
    let digest = crypto::hash(bytes);
    let mut output = [0; 32];
    for (i, slot) in output.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).expect("SHA256 hexadecimal");
    }
    output
}
