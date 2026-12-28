use crate::{Principal, Service};
use chrono::Duration;
use netgo_domain::{crypto, *};
use netgo_store::{Kind, Selection, UnitOfWork, get, list, put, select, transaction};
use serde_json::{Value, json};

const PENDING_POLICY: &str = "policy:pending";

impl Service {
    pub fn register_peer(&self, principal: &Principal, endpoints: Vec<String>) -> Result<Peer> {
        if endpoints.len() > 8
            || endpoints
                .iter()
                .any(|v| v.parse::<std::net::SocketAddr>().is_err())
        {
            return Err(Error::Invalid("invalid_peer_endpoints"));
        }
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            if current.device.client_type == "admin" {
                return Err(Error::Forbidden);
            }
            let mut device = current.device;
            if device.ip.is_empty() {
                let occupied: std::collections::HashSet<String> =
                    select(unit, Selection::OccupiedIps)?.into_iter().collect();
                let base = u32::from(self.config.overlay_cidr.network());
                let size = u32::MAX >> self.config.overlay_cidr.prefix_len();
                let address = (2..size)
                    .find_map(|offset| {
                        let ip = std::net::Ipv4Addr::from(base + offset).to_string();
                        (ip != self.config.site.gateway_ip && !occupied.contains(&ip)).then_some(ip)
                    })
                    .ok_or(Error::Capacity("network_address_capacity"))?;
                device.ip = address;
                device.peer_id = device.id.clone();
                put(unit, Kind::Device, &device.id, &device)?;
            }
            let peer = Peer {
                id: device.id.clone(),
                user_id: device.user_id,
                device_id: device.id,
                public_key: device.wireguard_key,
                ip: device.ip,
                endpoints,
                last_seen: now(),
            };
            put(unit, Kind::Peer, &peer.id, &peer)?;
            Ok(peer)
        })
    }
    pub fn acquire_lease(
        &self,
        principal: &Principal,
        peer_id: &str,
        generation: u64,
        replace: bool,
        key: &str,
    ) -> Result<Lease> {
        if generation == 0 || key.is_empty() || key.len() > 128 {
            return Err(Error::Invalid("invalid_session_request"));
        }
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            if current.device.client_type == "admin" {
                return Err(Error::Forbidden);
            }
            let peer: Peer = get(unit, Kind::Peer, peer_id)?;
            if peer.device_id != current.device.id
                || peer.user_id != current.user.id
                || peer.public_key != current.device.wireguard_key
                || peer.last_seen + Duration::seconds(15) <= now()
            {
                return Err(Error::Forbidden);
            }
            let op_key = format!(
                "lease-op:{}",
                crypto::hash(format!("{}:{key}", current.user.id))
            );
            let fingerprint = crypto::hash(format!(
                "{}:{}:{peer_id}:{generation}:{replace}",
                current.user.id, current.device.id
            ));
            if let Some(operation) = unit.get(Kind::Operation, &op_key)? {
                if operation["fingerprint"] != fingerprint {
                    return Err(Error::Conflict);
                }
                let lease: Lease = get(
                    unit,
                    Kind::Lease,
                    operation["lease_id"].as_str().ok_or(Error::Conflict)?,
                )?;
                if lease.expires_at <= now() {
                    return Err(Error::Conflict);
                }
                return Ok(lease);
            }
            let generation_key = format!("generation:{}", current.device.id);
            let previous: u64 = unit
                .secret(&generation_key)?
                .map(|bytes| serde_json::from_slice(&bytes))
                .transpose()?
                .unwrap_or(0);
            if generation <= previous {
                return Err(Error::Conflict);
            }
            let leases: Vec<Lease> = list(unit, Kind::Lease, Some(&current.user.id), "", 101)?;
            let others = leases
                .iter()
                .filter(|lease| lease.device_id != current.device.id && lease.expires_at > now())
                .count();
            if others >= current.user.max_sessions as usize && !replace {
                return Err(Error::Conflict);
            }
            for old in leases {
                if old.device_id == current.device.id || replace || old.expires_at <= now() {
                    unit.delete(Kind::Lease, &old.id)?;
                    self.close_remote_matching(
                        unit,
                        |remote| remote.controller_lease == old.id || remote.host_lease == old.id,
                        "lease_replaced",
                    )?;
                }
            }
            let lease = Lease {
                id: crypto::id(),
                user_id: current.user.id.clone(),
                device_id: current.device.id,
                peer_id: peer.id,
                ip: peer.ip,
                generation,
                expires_at: self.lease_expiry(&current.user, &current.credential),
                resources: Self::resources(unit, &current.user)?,
            };
            put(unit, Kind::Lease, &lease.id, &lease)?;
            unit.save_secret(&generation_key, &serde_json::to_vec(&generation)?)?;
            unit.put(Kind::Operation, &op_key, &json!({"fingerprint":fingerprint,"lease_id":lease.id,"user_id":current.user.id,"expires_at":now()+Duration::minutes(10)}))?;
            Self::audit(unit, &current.user.id, "session.acquire", &lease.id)?;
            self.apply_policy(unit)?;
            Ok(lease)
        })
    }
    fn lease_expiry(&self, user: &User, credential: &Credential) -> chrono::DateTime<chrono::Utc> {
        let mut expires = (now() + Duration::seconds(self.config.lease_seconds.into()))
            .min(credential.expires_at);
        if !never(user.expires_at) {
            expires = expires.min(user.expires_at);
        }
        expires
    }
    fn resources(unit: &dyn UnitOfWork, user: &User) -> Result<Vec<Resource>> {
        user.resources
            .iter()
            .map(|id| get::<Resource>(unit, Kind::Resource, id))
            .filter_map(|value| match value {
                Ok(resource) if resource.enabled => Some(Ok(resource)),
                Ok(_) | Err(Error::NotFound) => None,
                Err(error) => Some(Err(error)),
            })
            .collect()
    }
    pub fn renew_lease(&self, principal: &Principal, id: &str, generation: u64) -> Result<Lease> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut lease: Lease = get(unit, Kind::Lease, id)?;
            let peer: Peer = get(unit, Kind::Peer, &lease.peer_id)?;
            if lease.device_id != current.device.id
                || lease.user_id != current.user.id
                || lease.expires_at <= now()
                || lease.generation != generation
                || peer.last_seen + Duration::seconds(15) <= now()
                || peer.public_key != current.device.wireguard_key
                || peer.ip != lease.ip
            {
                return Err(Error::Forbidden);
            }
            let expiry = self.lease_expiry(&current.user, &current.credential);
            let resources = Self::resources(unit, &current.user)?;
            let immediate = expiry < lease.expires_at || resources != lease.resources;
            lease.expires_at = expiry;
            lease.resources = resources;
            put(unit, Kind::Lease, id, &lease)?;
            if immediate {
                self.apply_policy(unit)?;
            } else {
                // Persist the dirty bit with the lease. The next sweep coalesces
                // deadline extensions. Access changes and revocations are synchronous.
                unit.save_secret(PENDING_POLICY, b"1")?;
            }
            Ok(lease)
        })
    }
    pub fn revoke_lease(&self, principal: &Principal, id: &str, admin: bool) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, admin)?;
            if let Some(value) = unit.get(Kind::Lease, id)? {
                let lease: Lease = serde_json::from_value(value)?;
                if !admin && lease.user_id != current.user.id {
                    return Err(Error::Forbidden);
                }
                unit.delete(Kind::Lease, id)?;
                self.close_remote_matching(
                    unit,
                    |remote| remote.controller_lease == id || remote.host_lease == id,
                    "lease_removed",
                )?;
                Self::audit(unit, &current.user.id, "session.revoke", id)?;
                self.apply_policy(unit)?;
            }
            Ok(json!({"revoked":true}))
        })
    }
    pub(crate) fn delete_owned(unit: &mut dyn UnitOfWork, kind: Kind, owner: &str) -> Result<()> {
        loop {
            let batch = unit.list(kind, Some(owner), "", 256)?;
            if batch.is_empty() {
                return Ok(());
            }
            for value in batch {
                unit.delete(kind, value["_storage_key"].as_str().ok_or(Error::Schema)?)?;
            }
        }
    }
    pub(crate) fn revoke_owner(
        &self,
        unit: &mut dyn UnitOfWork,
        owner: &str,
        reason: &str,
    ) -> Result<()> {
        for kind in [Kind::Credential, Kind::Lease] {
            Self::delete_owned(unit, kind, owner)?;
        }
        let devices: Vec<String> = select(unit, Selection::DeviceIds { owner })?;
        self.close_remote_matching(
            unit,
            |remote| remote.user_id == owner || devices.contains(&remote.host_id),
            reason,
        )?;
        Ok(())
    }
    pub(crate) fn revoke_resource(&self, unit: &mut dyn UnitOfWork, resource: &str) -> Result<()> {
        for lease in select::<Lease>(
            unit,
            Selection::ActiveLeases {
                now_ms: now().timestamp_millis(),
            },
        )? {
            if lease.resources.iter().any(|r| r.id == resource) {
                unit.delete(Kind::Lease, &lease.id)?;
                self.close_remote_matching(
                    unit,
                    |r| r.controller_lease == lease.id || r.host_lease == lease.id,
                    "resource_changed",
                )?;
            }
        }
        Ok(())
    }
    pub(crate) fn apply_policy(&self, unit: &mut dyn UnitOfWork) -> Result<()> {
        let gate = self.gate.clone();
        unit.on_failure(std::sync::Arc::new(move || {
            let _ = gate.fail_closed();
        }));
        let now_ms = now().timestamp_millis();
        let leases = select(unit, Selection::ActiveLeases { now_ms })?;
        let mut routes = Vec::new();
        for remote in select::<RemoteSession>(unit, Selection::Live)? {
            if remote.state == "closed" || remote.expires_at <= now() {
                continue;
            }
            if let (Ok(controller), Ok(host), Ok(info)) = (
                get::<Device>(unit, Kind::Device, &remote.controller_id),
                get::<Device>(unit, Kind::Device, &remote.host_id),
                get::<Host>(unit, Kind::Host, &remote.host_id),
            ) {
                routes.push(RemoteRoute {
                    id: remote.id,
                    controller_ip: controller.ip,
                    host_ip: host.ip,
                    port: info.port,
                });
            }
        }
        let revision = unit.revision(true)?;
        let peers = select(unit, Selection::LeasedPeers { now_ms })?;
        unit.remove_secret(PENDING_POLICY)?;
        self.gate
            .apply(&NetworkPolicy {
                revision,
                leases,
                remote_routes: routes,
                peers,
            })
            .inspect_err(|_| {
                let _ = self.gate.fail_closed();
            })
    }
    pub fn sweep(&self) -> Result<()> {
        transaction(self.repository.as_ref(), true, |unit| {
            let mut changed = unit.secret(PENDING_POLICY)?.is_some();
            if !changed && let Ok(status) = self.gate.status() {
                changed = status["applied"] != true
                    || status["revision"].as_u64() != Some(unit.revision(false)?);
            }
            let at = now();
            for kind in [Kind::Lease, Kind::Operation, Kind::Credential] {
                for id in select::<String>(
                    unit,
                    Selection::Expired {
                        kind,
                        now_ms: at.timestamp_millis(),
                    },
                )? {
                    unit.delete(kind, &id)?;
                    changed |= matches!(kind, Kind::Lease);
                }
            }
            for id in select::<String>(unit, Selection::UnusedAdmins)? {
                unit.remove_secret(&format!("refresh:{id}"))?;
                unit.delete(Kind::Device, &id)?;
            }
            let before = (at - Duration::hours(24)).to_rfc3339();
            for id in select::<String>(unit, Selection::OldHistory { before: &before })? {
                unit.delete(Kind::Remote, &id)?;
            }
            for mut remote in select::<RemoteSession>(unit, Selection::Live)? {
                if remote.state != "closed" && !self.remote_valid(unit, &remote)? {
                    remote.close(now(), "authorization_expired");
                    put(unit, Kind::Remote, &remote.id, &remote)?;
                    Self::audit(unit, "system", "remote.session.expire", &remote.id)?;
                    changed = true;
                }
            }
            if changed {
                self.apply_policy(unit)?;
            }
            Ok(())
        })
    }
}
