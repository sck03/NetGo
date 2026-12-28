//! Immutable device topology and short-lived lease/relay updates.
use crate::{Principal, Service};
use chrono::Duration;
use netgo_domain::*;
use netgo_store::{Selection, select, transaction};

impl Service {
    fn relay_ticket(&self, lease: &Lease, now_ms: i64) -> Result<RelayToken> {
        let claims = RelayClaims {
            site_id: self.config.site.id.clone(),
            device_id: lease.device_id.clone(),
            nonce: crypto::id(),
            issued_ms: now_ms,
            expires_ms: lease.expires_at.timestamp_millis().min(now_ms + 30_000),
        };
        let signature = crypto::sign(&self.signing_key, &serde_json::to_vec(&claims)?);
        Ok(RelayToken { claims, signature })
    }

    pub fn network_peers(&self, principal: &Principal) -> Result<NetworkPlan> {
        self.plan(principal, "", true)
    }

    pub(crate) fn plan(
        &self,
        principal: &Principal,
        previous: &str,
        renew_relay: bool,
    ) -> Result<NetworkPlan> {
        let (lease, mut peers, remote_routes, revision) =
            transaction(self.repository.as_ref(), false, |unit| {
                let current = Self::principal(unit, &principal.token_hash, false)?;
                let lease = Self::active_lease(unit, &current.device).map_err(|e| match e {
                    Error::Unavailable("remote_host_unavailable") => Error::Forbidden,
                    other => other,
                })?;
                let device = &current.device.id;
                let now_ms = now().timestamp_millis();
                let peers = select::<Peer>(unit, Selection::DevicePeers { device, now_ms })?;
                let routes = select(
                    unit,
                    Selection::RemoteRoutes {
                        device: Some(device),
                        now_ms,
                    },
                )?;
                Ok((lease, peers, routes, unit.revision(false)?))
            })?;
        let at = now();
        peers.retain(|p| p.last_seen + Duration::seconds(15) > at);
        let site = &self.config.site;
        peers.push(Peer {
            id: site.gateway_peer_id.clone(),
            user_id: String::new(),
            device_id: site.gateway_peer_id.clone(),
            public_key: site.gateway_key.clone(),
            ip: site.gateway_ip.clone(),
            endpoints: site.gateway_candidates.clone(),
            last_seen: at,
        });
        // Heartbeats and deadlines change every cycle, connectivity does not.
        let routing: Vec<_> = peers
            .iter()
            .map(|p| (&p.id, &p.public_key, &p.ip, &p.endpoints))
            .collect();
        let topology_id = crypto::hash(serde_json::to_vec(&(
            site.config_revision,
            self.config.overlay_cidr,
            &routing,
            &remote_routes,
            &site.internet_dns,
            &site.relays,
        ))?);
        let changed = topology_id != previous;
        let topology = changed.then(|| NetworkTopology {
            peers,
            remote_routes,
            overlay_cidr: self.config.overlay_cidr,
            gateway: site.gateway_ip.clone(),
            relays: site.relays.clone(),
            dns: site.internet_dns.clone(),
        });
        let server_unix_ms = at.timestamp_millis();
        let relay_ticket = (!site.relays.is_empty() && (renew_relay || changed))
            .then(|| self.relay_ticket(&lease, server_unix_ms))
            .transpose()?;
        Ok(NetworkPlan {
            lease,
            topology_id,
            topology,
            relay_ticket,
            server_unix_ms,
            revision,
        })
    }
}
