//! Data-plane DTOs deliberately omit account, audit and display metadata.
use crate::{Error, Lease, Peer, RemoteRoute, Resource, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_GATEWAY_ENTRIES: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TunnelPeer {
    pub id: String,
    pub public_key: String,
    pub ip: String,
    pub endpoints: Vec<String>,
}

impl From<Peer> for TunnelPeer {
    fn from(peer: Peer) -> Self {
        Self {
            id: peer.id,
            public_key: peer.public_key,
            ip: peer.ip,
            endpoints: peer.endpoints,
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRule {
    pub cidr: String,
    pub protocol: String,
    pub ports: Vec<u16>,
}

impl From<Resource> for AccessRule {
    fn from(resource: Resource) -> Self {
        Self {
            cidr: resource.cidr,
            protocol: resource.protocol,
            ports: resource.ports,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PolicyLease {
    pub ip: String,
    pub expires_at: DateTime<Utc>,
    pub rules: Vec<usize>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct NetworkPolicy {
    pub revision: u64,
    pub rules: Vec<AccessRule>,
    pub leases: Vec<PolicyLease>,
    pub remote_routes: Vec<RemoteRoute>,
    pub peers: Vec<TunnelPeer>,
}

impl NetworkPolicy {
    pub fn build(
        revision: u64,
        leases: Vec<Lease>,
        remote_routes: Vec<RemoteRoute>,
        peers: Vec<TunnelPeer>,
    ) -> Self {
        let mut unique = HashMap::new();
        let mut rules = Vec::new();
        let leases = leases
            .into_iter()
            .map(|lease| {
                let mut indices: Vec<_> = lease
                    .resources
                    .into_iter()
                    .filter(|resource| resource.enabled)
                    .map(|resource| {
                        let rule = AccessRule::from(resource);
                        *unique.entry(rule.clone()).or_insert_with(|| {
                            rules.push(rule);
                            rules.len() - 1
                        })
                    })
                    .collect();
                indices.sort_unstable();
                indices.dedup();
                PolicyLease {
                    ip: lease.ip,
                    expires_at: lease.expires_at,
                    rules: indices,
                }
            })
            .collect();
        Self {
            revision,
            rules,
            leases,
            remote_routes,
            peers,
        }
    }

    pub fn validate_capacity(&self) -> Result<()> {
        if [
            self.leases.len(),
            self.remote_routes.len(),
            self.peers.len(),
        ]
        .into_iter()
        .any(|n| n > MAX_GATEWAY_ENTRIES)
        {
            return Err(Error::Capacity("gateway_capacity_exceeded"));
        }
        Ok(())
    }
}
