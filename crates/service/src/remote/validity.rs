//! Shared authorization checks for individual transitions and batched expiry sweeps.
use super::*;
use chrono::{DateTime, Utc};
use netgo_store::REMOTE_CHECK_BATCH;

#[derive(Deserialize)]
struct RemoteCheck {
    remote: RemoteSession,
    #[serde(flatten)]
    context: RemoteContext,
}

#[derive(Deserialize)]
struct RemoteContext {
    credential: Option<Credential>,
    controller: Option<User>,
    controller_device: Option<Device>,
    host: Option<Host>,
    host_device: Option<Device>,
    host_user: Option<User>,
    grant: Option<RemoteGrant>,
    controller_lease: Option<Lease>,
    host_lease: Option<Lease>,
}

impl RemoteContext {
    fn valid_at(&self, remote: &RemoteSession, at: DateTime<Utc>) -> bool {
        let (
            Some(credential),
            Some(controller),
            Some(controller_device),
            Some(host),
            Some(host_device),
            Some(host_user),
            Some(grant),
            Some(controller_lease),
            Some(host_lease),
        ) = (
            &self.credential,
            &self.controller,
            &self.controller_device,
            &self.host,
            &self.host_device,
            &self.host_user,
            &self.grant,
            &self.controller_lease,
            &self.host_lease,
        )
        else {
            return false;
        };
        remote.state != RemotePhase::Closed
            && remote.expires_at > at
            && remote.issued_at <= at
            && credential.expires_at > at
            && controller.active(at)
            && credential.auth_revision == controller.auth_revision
            && controller_device.user_id == controller.id
            && host.enabled
            && host.boot == remote.host_boot
            && host.last_seen + Duration::seconds(15) > at
            && host_user.active(at)
            && grant.revision == remote.policy_revision
            && (never(grant.expires_at) || grant.expires_at > at)
            && remote.capabilities & !(grant.capabilities & host.capabilities) == 0
            && controller_device.id == remote.controller_id
            && controller_lease.device_id == controller_device.id
            && controller_lease.expires_at > at
            && controller_lease.peer_id == controller_device.peer_id
            && controller_lease.ip == controller_device.ip
            && host_lease.device_id == host_device.id
            && host_lease.expires_at > at
            && host_lease.peer_id == host_device.peer_id
            && host_lease.ip == host_device.ip
    }
}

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
            let host_user = get(unit, Kind::User, &host_device.user_id)?;
            Ok(RemoteContext {
                credential: Some(principal.credential),
                controller: Some(principal.user),
                controller_device: Some(principal.device),
                host: Some(host),
                host_device: Some(host_device),
                host_user: Some(host_user),
                grant: Some(get(unit, Kind::Grant, &remote.grant_id)?),
                controller_lease: Some(get(unit, Kind::Lease, &remote.controller_lease)?),
                host_lease: Some(get(unit, Kind::Lease, &remote.host_lease)?),
            }
            .valid_at(remote, now()))
        };
        match check() {
            Ok(value) => Ok(value),
            Err(Error::Unauthorized | Error::Forbidden | Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn invalid_remote_sessions(&self) -> Result<Vec<String>> {
        let mut after = String::new();
        let mut invalid = Vec::new();
        loop {
            // Healthy sessions are checked on readers, without occupying the writer.
            let checks: Vec<RemoteCheck> = transaction(self.repository.as_ref(), false, |unit| {
                select(unit, Selection::RemoteCheckPage { after: &after })
            })?;
            let Some(last) = checks.last() else { break };
            after = last.remote.host_id.clone();
            let done = checks.len() < REMOTE_CHECK_BATCH;
            let at = now();
            invalid.extend(checks.into_iter().filter_map(|check| {
                (!check.context.valid_at(&check.remote, at)).then_some(check.remote.id)
            }));
            if done {
                break;
            }
        }
        Ok(invalid)
    }

    pub(crate) fn expire_remote_sessions(
        &self,
        unit: &mut dyn UnitOfWork,
        candidates: &[String],
    ) -> Result<bool> {
        let mut changed = false;
        for ids in candidates.chunks(REMOTE_CHECK_BATCH) {
            // A lease or heartbeat may have renewed after the read snapshot.
            // Recheck each candidate against the current write transaction.
            for check in select::<RemoteCheck>(unit, Selection::RemoteChecks { ids })? {
                let at = now();
                if !check.context.valid_at(&check.remote, at) {
                    let mut remote = check.remote;
                    remote.close(at, "authorization_expired");
                    put(unit, Kind::Remote, &remote.id, &remote)?;
                    Self::audit(unit, "system", "remote.session.expire", &remote.id)?;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }
}
