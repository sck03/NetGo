use crate::{Principal, Service};
use chrono::Duration;
use netgo_domain::{crypto, *};
use netgo_store::{Kind, UnitOfWork, get, list, put, transaction};
use serde_json::{Value, json};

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
                let occupied: Vec<Peer> = list(unit, Kind::Peer, None, "", 100_000)?;
                let base = u32::from(self.config.overlay_cidr.network());
                let size = u32::MAX >> self.config.overlay_cidr.prefix_len();
                let address = (2..size)
                    .find_map(|offset| {
                        let ip = std::net::Ipv4Addr::from(base + offset).to_string();
                        (ip != self.config.site.gateway_ip
                            && !occupied.iter().any(|peer| peer.ip == ip))
                        .then_some(ip)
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
            lease.expires_at = self.lease_expiry(&current.user, &current.credential);
            lease.resources = Self::resources(unit, &current.user)?;
            put(unit, Kind::Lease, id, &lease)?;
            self.apply_policy(unit)?;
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
    pub(crate) fn remove_device_credentials(
        &self,
        unit: &mut dyn UnitOfWork,
        device: &str,
        owner: &str,
    ) -> Result<()> {
        for value in unit.list(Kind::Credential, Some(owner), "", 100_000)? {
            if value["device_id"] == device {
                if let Some(key) = value["_storage_key"].as_str() {
                    unit.delete(Kind::Credential, key)?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn revoke_owner(
        &self,
        unit: &mut dyn UnitOfWork,
        owner: &str,
        reason: &str,
    ) -> Result<()> {
        for kind in [Kind::Credential, Kind::Lease] {
            for value in unit.list(kind, Some(owner), "", 100_000)? {
                if let Some(key) = value["_storage_key"].as_str() {
                    unit.delete(kind, key)?;
                }
            }
        }
        let devices: Vec<Device> = list(unit, Kind::Device, Some(owner), "", 101)?;
        self.close_remote_matching(
            unit,
            |remote| remote.user_id == owner || devices.iter().any(|d| d.id == remote.host_id),
            reason,
        )?;
        Ok(())
    }
    pub(crate) fn revoke_resource(&self, unit: &mut dyn UnitOfWork, resource: &str) -> Result<()> {
        for lease in list::<Lease>(unit, Kind::Lease, None, "", 100_000)? {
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
        let leases: Vec<Lease> = list::<Lease>(unit, Kind::Lease, None, "", 100_000)?
            .into_iter()
            .filter(|l| l.expires_at > now())
            .collect();
        let mut routes = Vec::new();
        for remote in list::<RemoteSession>(unit, Kind::Remote, None, "", 100_000)? {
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
        let peers = list::<Peer>(unit, Kind::Peer, None, "", 100_000)?;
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
            let mut changed = false;
            for lease in list::<Lease>(unit, Kind::Lease, None, "", 100_000)? {
                if lease.expires_at <= now() {
                    unit.delete(Kind::Lease, &lease.id)?;
                    changed = true;
                }
            }
            for mut remote in list::<RemoteSession>(unit, Kind::Remote, None, "", 100_000)? {
                if remote.state != "closed" && !self.remote_valid(unit, &remote)? {
                    remote.close(now(), "authorization_expired");
                    put(unit, Kind::Remote, &remote.id, &remote)?;
                    Self::audit(unit, "system", "remote.session.expire", &remote.id)?;
                    changed = true;
                } else if remote.state == "closed" && remote.closed_at + Duration::hours(24) < now()
                {
                    unit.delete(Kind::Remote, &remote.id)?;
                }
            }
            for operation in unit.list(Kind::Operation, None, "", 100_000)? {
                if operation["expires_at"]
                    .as_str()
                    .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
                    .is_some_and(|v| v < now())
                {
                    if let Some(key) = operation["_storage_key"].as_str() {
                        unit.delete(Kind::Operation, key)?;
                    }
                }
            }
            if changed {
                self.apply_policy(unit)?;
            }
            Ok(())
        })
    }
}
