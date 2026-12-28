//! Site remote authorization. Media and socket ownership remain in the client runtime.
mod inventory;
#[cfg(test)]
mod inventory_tests;
mod lifecycle;
use crate::{Principal, Service};
use chrono::Duration;
use netgo_domain::{crypto, ticket, *};
use netgo_store::{Kind, Selection, UnitOfWork, get, put, select, transaction};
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
    pub(crate) fn active_lease(unit: &dyn UnitOfWork, device: &Device) -> Result<Lease> {
        select::<Lease>(unit, Selection::DeviceLeases { device: &device.id })?
            .into_iter()
            .find(|l| {
                l.user_id == device.user_id
                    && l.device_id == device.id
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
        for mut remote in select::<RemoteSession>(unit, Selection::Live)? {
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
            if let Some(old) = &old
                && old.capabilities == input.capabilities
                && old.expires_at == input.expires_at
            {
                let mut value = serde_json::to_value(old)?;
                value["active"] = true.into();
                return Ok(value);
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
}
