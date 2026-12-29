//! Reservation, verification and activation are separate transactional transitions.
use super::*;

impl Service {
    pub(crate) fn remote_valid(
        &self,
        unit: &dyn UnitOfWork,
        remote: &RemoteSession,
    ) -> Result<bool> {
        let check = || -> Result<bool> {
            if remote.state == RemotePhase::Closed
                || remote.expires_at <= now()
                || remote.issued_at > now()
            {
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
        let user: User = get(unit, Kind::User, &remote.user_id)?;
        let controller_label = if user.name.trim().is_empty() || user.name == user.alias {
            user.alias
        } else {
            format!("{} (@{})", user.name, user.alias)
        };
        Ok(Authorization {
            controller_label,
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
        if !capabilities_valid(request.capabilities)
            || !(16..=128).contains(&key.len())
            || request.host_id == principal.device.id
        {
            return Err(Error::Invalid("invalid_remote_request"));
        }
        self.reserve(Kind::Remote, |unit, created| {
            let mut current = Self::principal(unit, &principal.token_hash, false)?;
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
                "{}:{}:{}:{}",
                current.user.id,
                current.device.id,
                host.id,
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
            if unit.remote_count()? >= 65_536 {
                return Err(Error::Capacity("remote_capacity_exceeded"));
            }
            let mut active = 0;
            for mut remote in select::<RemoteSession>(
                unit,
                Selection::Reservations {
                    host: &host.id,
                    owner: &current.user.id,
                },
            )? {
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
            let generation = current.device.remote_generation.checked_add(1).ok_or(Error::Conflict)?;
            current.device.remote_generation = generation;
            put(unit, Kind::Device, &current.device.id, &current.device)?;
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
                generation,
                policy_revision: grant.revision,
                sequence: 1,
                requested_capabilities: request.capabilities,
                policy_capabilities: grant.capabilities & host.capabilities,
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
                state: RemotePhase::Issued,
                controller_lease: controller_lease.id,
                host_lease: host_lease.id,
                controller_auth: current.token_hash,
            };
            put(unit, Kind::Remote, &remote.id, &remote)?;
            unit.put(Kind::Operation, &op_key, &json!({"fingerprint":fingerprint,"session_id":remote.id,"user_id":current.user.id,"expires_at":now()+Duration::minutes(10)}))?;
            Self::audit(unit, &current.user.id, "remote.session.issue", &remote.id)?;
            *created = Some(remote.id.clone());
            self.admit_policy(unit)?;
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
                || remote.state != RemotePhase::Issued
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
            remote.state = RemotePhase::Confirming;
            put(unit, Kind::Remote, id, &remote)?;
            Self::audit(unit, &current.user.id, "remote.session.verify", id)?;
            self.authorization(unit, remote)
        })
    }

    pub fn activate_remote(
        &self,
        principal: &Principal,
        id: &str,
        approval: RemoteActivation,
    ) -> Result<Authorization> {
        transaction(self.repository.as_ref(), true, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut remote: RemoteSession = get(unit, Kind::Remote, id)?;
            if current.device.id != remote.host_id || !self.remote_valid(unit, &remote)? {
                return Err(Error::Forbidden);
            }
            remote.activate(approval, now())?;
            put(unit, Kind::Remote, id, &remote)?;
            Self::audit(unit, &current.user.id, "remote.session.activate", id)?;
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
                || remote.state != RemotePhase::Active
                || !self.remote_valid(unit, &remote)?
            {
                return Err(Error::Forbidden);
            }
            // A lost response may cause the controller to repeat the last renewal.
            // Return the existing authorization without extending it a second time.
            if sequence > 0 && sequence.checked_add(1) == Some(remote.sequence) {
                return self.authorization(unit, remote);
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
    pub fn close_remote(&self, principal: &Principal, id: &str, detail: &str) -> Result<Value> {
        self.policy_change(|unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            let mut remote: RemoteSession = get(unit, Kind::Remote, id)?;
            let reason = if current.device.id == remote.controller_id {
                match detail {
                    "setup_failed" | "decoder_failed" => detail,
                    _ => "controller_closed",
                }
            } else if current.device.id == remote.host_id {
                match detail {
                    "declined" | "consent_timeout" | "capture_failed" | "setup_failed" => detail,
                    _ => "host_closed",
                }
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
}
fn hex_digest(bytes: &[u8]) -> [u8; 32] {
    let digest = crypto::hash(bytes);
    let mut output = [0; 32];
    for (i, slot) in output.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).expect("SHA256 hexadecimal");
    }
    output
}
