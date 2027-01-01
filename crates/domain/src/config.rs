use crate::{Error, PROTOCOL, Resource, Result};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Candidate {
    #[serde(rename = "ID")]
    pub id: String,
    pub address: String,
    pub kind: String,
    /// UDP binding discovery uses the selected control IP, including after DNS reselection.
    pub stun_port: u16,
}
pub const GATEWAY_PORT: u16 = 18500;
pub const RELAY_STUN_PORT: u16 = 3478;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayEndpoint {
    pub address: SocketAddr,
    pub ca: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Profile {
    pub protocol: u32,
    pub config_revision: u64,
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub origin: String,
    pub candidates: Vec<Candidate>,
    #[serde(rename = "CA")]
    pub ca: String,
    #[serde(rename = "GatewayIP")]
    pub gateway_ip: String,
    #[serde(rename = "GatewayPeerID", default)]
    pub gateway_peer_id: String,
    #[serde(default, rename = "InternetDNS")]
    pub internet_dns: Vec<String>,
    #[serde(default)]
    pub gateway_key: String,
    #[serde(default)]
    pub gateway_candidates: Vec<String>,
    #[serde(default)]
    pub relays: Vec<RelayEndpoint>,
}
impl Profile {
    pub fn bump_revision(&mut self) -> Result<()> {
        self.config_revision = self
            .config_revision
            .checked_add(1)
            .ok_or(Error::Invalid("configuration_revision_overflow"))?;
        Ok(())
    }

    /// Direct entries are managed independently of the paired relay. Apply
    /// changes to a copy so a failed validation preserves order and revision.
    pub fn edit_direct(&mut self, id: String, endpoint: Option<(String, u16)>) -> Result<()> {
        let mut next = self.clone();
        let position = next
            .candidates
            .iter()
            .position(|candidate| candidate.id == id);
        if position.is_some_and(|i| next.candidates[i].kind != "direct") {
            return Err(Error::Invalid("paired_candidate_requires_pairing"));
        }
        match endpoint {
            Some((address, stun_port)) => {
                let candidate = Candidate {
                    id,
                    address,
                    kind: "direct".into(),
                    stun_port,
                };
                if let Some(i) = position {
                    if next.candidates[i] == candidate {
                        return Ok(());
                    }
                    next.candidates[i] = candidate;
                } else {
                    next.candidates.push(candidate);
                }
            }
            None => {
                next.candidates.remove(position.ok_or(Error::NotFound)?);
            }
        }
        next.bump_revision()?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// An existing site can only change identity after an explicit trust decision.
    pub fn validate_update(&self, previous: &Self, trusted: bool) -> Result<()> {
        if self.id != previous.id {
            return Err(Error::Invalid("invalid_profile"));
        }
        if self.config_revision < previous.config_revision {
            return Err(Error::Invalid("profile_revision_rollback"));
        }
        if (self.origin != previous.origin || self.ca != previous.ca) && !trusted {
            return Err(Error::Invalid("site_trust_changed"));
        }
        if self.config_revision == previous.config_revision && self != previous {
            return Err(Error::Invalid("profile_revision_conflict"));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.protocol != PROTOCOL {
            return Err(Error::Protocol);
        }
        // The site maintains one paired reverse uplink, so advertising further
        // relays would promise failover that the site cannot provide.
        if self.relays.len() > 1 {
            return Err(Error::Invalid("only_one_paired_relay_supported"));
        }
        if self
            .relays
            .iter()
            .any(|relay| relay.address.port() == 0 || relay.ca.len() > 32_768)
        {
            return Err(Error::Invalid("invalid_relay_endpoint"));
        }
        if !valid_id(&self.id)
            || self.name.is_empty()
            || self.name.len() > 256
            || self.ca.len() > 32_768
            || self.candidates.is_empty()
            || self.candidates.len() > 8
        {
            return Err(Error::Invalid("invalid_profile"));
        }
        let origin = url::Url::parse(&self.origin).map_err(|_| Error::Invalid("invalid_origin"))?;
        if origin.scheme() != "https"
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
            || origin.path() != "/"
            || origin.host_str().is_none()
        {
            return Err(Error::Invalid("invalid_origin"));
        }
        self.gateway_ip
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| Error::Invalid("invalid_gateway"))?;
        let mut ids = std::collections::HashSet::new();
        for candidate in &self.candidates {
            if !valid_id(&candidate.id)
                || !ids.insert(&candidate.id)
                || candidate.stun_port == 0
                || !["direct", "auxiliary"].contains(&candidate.kind.as_str())
                || candidate
                    .address
                    .rsplit_once(':')
                    .and_then(|(_, port)| port.parse::<u16>().ok())
                    .is_none_or(|port| port == 0)
                || url::Url::parse(&format!("https://{}", candidate.address))
                    .ok()
                    .is_none_or(|u| {
                        u.host_str().is_none()
                            || u.path() != "/"
                            || !u.username().is_empty()
                            || u.password().is_some()
                            || u.query().is_some()
                            || u.fragment().is_some()
                    })
            {
                return Err(Error::Invalid("invalid_candidate"));
            }
        }
        if !self.candidates.iter().any(|c| c.kind == "direct") {
            return Err(Error::Invalid("direct_candidate_required"));
        }
        for dns in &self.internet_dns {
            dns.parse::<IpAddr>()
                .map_err(|_| Error::Invalid("invalid_dns"))?;
        }
        if self
            .gateway_candidates
            .iter()
            .any(|value| !matches!(value.parse::<SocketAddr>(), Ok(address) if address.port() != 0))
        {
            return Err(Error::Invalid("invalid_gateway_endpoint"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bypass {
    pub enabled: bool,
    pub gateway: String,
    pub dns: Vec<String>,
    pub fake_ip_cidr: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub site: Profile,
    pub listen: SocketAddr,
    pub database: PathBuf,
    pub tls_certificate: PathBuf,
    pub tls_key: PathBuf,
    pub signing_key: PathBuf,
    pub helper_socket: PathBuf,
    pub interface: String,
    pub lan_interface: String,
    pub overlay_cidr: Ipv4Net,
    pub local_cidrs: Vec<Ipv4Net>,
    pub lease_seconds: u32,
    #[serde(default)]
    pub bypass: Bypass,
}
impl ServerConfig {
    /// Both the gateway and the site's local relay endpoint use this UDP port.
    pub fn gateway_port(&self) -> u16 {
        self.site
            .gateway_candidates
            .first()
            .and_then(|value| value.parse::<SocketAddr>().ok())
            .map_or(GATEWAY_PORT, |address| address.port())
    }

    pub fn validate(&self) -> Result<()> {
        self.site.validate()?;
        if self.listen.port() == 0
            || !(15..=120).contains(&self.lease_seconds)
            || !valid_id(&self.interface)
            || self.interface.len() > 15
            || !valid_id(&self.lan_interface)
            || self.lan_interface.len() > 15
            || self.interface == self.lan_interface
            || self.overlay_cidr.prefix_len() < 8
        {
            return Err(Error::Invalid("invalid_configuration"));
        }
        for cidr in &self.local_cidrs {
            if cidr.prefix_len() == 0
                || cidr.contains(&self.overlay_cidr.network())
                || self.overlay_cidr.contains(&cidr.network())
            {
                return Err(Error::Invalid("conflicting_network"));
            }
        }
        if self.bypass.enabled {
            let gateway = self
                .bypass
                .gateway
                .parse::<std::net::Ipv4Addr>()
                .map_err(|_| Error::Invalid("invalid_bypass"))?;
            if !self.local_cidrs.iter().any(|cidr| cidr.contains(&gateway))
                || self.bypass.dns.is_empty()
                || self.bypass.dns != self.site.internet_dns
            {
                return Err(Error::Invalid("invalid_bypass"));
            }
        } else if !self.site.internet_dns.is_empty() {
            return Err(Error::Invalid("internet_dns_requires_bypass"));
        }
        Ok(())
    }
    pub fn validate_resource(&self, resource: &Resource) -> Result<()> {
        if !valid_id(&resource.id) || resource.name.is_empty() || resource.name.len() > 256 {
            return Err(Error::Invalid("invalid_resource"));
        }
        self.validate_access(
            &resource.cidr,
            &resource.protocol,
            &resource.ports,
            resource.enabled,
        )
    }
    pub fn validate_access(
        &self,
        network: &str,
        protocol: &str,
        ports: &[u16],
        enabled: bool,
    ) -> Result<()> {
        if protocol == "internet" {
            if network != "0.0.0.0/0" || !ports.is_empty() || (enabled && !self.bypass.enabled) {
                return Err(Error::Invalid("internet_resource_requires_bypass"));
            }
            return Ok(());
        }
        let cidr: Ipv4Net = network
            .parse()
            .map_err(|_| Error::Invalid("invalid_resource_cidr"))?;
        if cidr.prefix_len() == 0
            || cidr.to_string() != network
            || !self
                .local_cidrs
                .iter()
                .any(|lan| lan.contains(&cidr.network()) && lan.prefix_len() <= cidr.prefix_len())
        {
            return Err(Error::Invalid("resource_outside_lan"));
        }
        match protocol {
            "icmp" if ports.is_empty() => Ok(()),
            "tcp" | "udp" if !ports.is_empty() && ports.len() <= 64 && !ports.contains(&0) => {
                Ok(())
            }
            _ => Err(Error::Invalid("invalid_resource_protocol")),
        }
    }
}
pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_rejects_unavailable_relay_failover() {
        let mut profile: Profile =
            serde_json::from_str(include_str!("../../../tests/contracts/profiles.json")).unwrap();
        let relay = RelayEndpoint {
            address: "127.0.0.1:28443".parse().unwrap(),
            ca: String::new(),
        };
        profile.relays = vec![relay.clone()];
        profile.validate().unwrap();
        profile.relays.push(relay);
        assert!(matches!(
            profile.validate(),
            Err(Error::Invalid("only_one_paired_relay_supported"))
        ));
        profile.relays.pop();
        profile.relays[0].address.set_port(0);
        assert!(matches!(
            profile.validate(),
            Err(Error::Invalid("invalid_relay_endpoint"))
        ));
    }
    #[test]
    fn direct_entry_changes_preserve_relay_and_revision_on_error() {
        let original: Profile =
            serde_json::from_str(include_str!("../../../tests/contracts/profiles.json")).unwrap();
        let mut profile = original.clone();
        let endpoint = || Some(("wan.example:10443".into(), 46000));
        assert!(profile.edit_direct("vps".into(), endpoint()).is_err());
        assert!(profile.edit_direct("vps".into(), None).is_err());
        assert!(profile.edit_direct("lan".into(), None).is_err());
        assert!(profile.edit_direct("missing".into(), None).is_err());
        assert_eq!(profile, original);
        profile.edit_direct("lan".into(), endpoint()).unwrap();
        profile.edit_direct("lan".into(), endpoint()).unwrap();
        assert_eq!(profile.candidates[0].stun_port, 46000);
        assert_eq!(profile.candidates[1], original.candidates[1]);
        assert_eq!(profile.config_revision, original.config_revision + 1);
        profile.config_revision = u64::MAX;
        assert!(profile.edit_direct("wan".into(), endpoint()).is_err());
        assert_eq!(profile.candidates.len(), 2);
        profile.gateway_candidates.push("127.0.0.1:0".into());
        assert!(profile.validate().is_err());
    }

    #[test]
    fn native_profile_fields_and_default_https_candidate() {
        let profile: Profile =
            serde_json::from_str(include_str!("../../../tests/contracts/profiles.json")).unwrap();
        profile.validate().unwrap();
        let wire = serde_json::to_value(&profile).unwrap();
        assert_eq!(wire["ID"], "native-test");
        assert_eq!(wire["CA"], "");
        assert_eq!(wire["Candidates"][0]["StunPort"], GATEWAY_PORT);
        assert_eq!(wire["Candidates"][1]["StunPort"], RELAY_STUN_PORT);
        let mut incomplete = wire.clone();
        incomplete["Candidates"][0]
            .as_object_mut()
            .unwrap()
            .remove("StunPort");
        assert!(serde_json::from_value::<Profile>(incomplete).is_err());
        assert!(wire.get("Id").is_none());
        let mut next: Profile = serde_json::from_value(wire).unwrap();
        next.validate_update(&profile, false).unwrap();
        next.candidates[1].stun_port = 0;
        assert!(matches!(
            next.validate(),
            Err(Error::Invalid("invalid_candidate"))
        ));
        next.candidates[1].stun_port = RELAY_STUN_PORT;
        next.candidates[0].address = "wan.example:443".into();
        assert!(next.validate_update(&profile, true).is_err());
        next.config_revision += 1;
        next.validate_update(&profile, false).unwrap();
        assert!(profile.validate_update(&next, true).is_err());
        next.origin = "https://new.example".into();
        assert!(next.validate_update(&profile, false).is_err());
        next.validate_update(&profile, true).unwrap();
        next.protocol -= 1;
        assert!(matches!(next.validate(), Err(Error::Protocol)));
    }
}
