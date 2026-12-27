use crate::{Error, PROTOCOL, Resource, Result};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Candidate {
    #[serde(rename = "ID")]
    pub id: String,
    pub address: String,
    pub kind: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RelayEndpoint {
    pub address: SocketAddr,
    pub ca: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    #[serde(default)]
    pub local_relay: String,
    #[serde(default)]
    pub auxiliary_relay: String,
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
    pub fn validate(&self) -> Result<()> {
        if self.protocol != PROTOCOL {
            return Err(Error::Protocol);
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
        if !self.gateway_key.is_empty()
            && self
                .gateway_candidates
                .iter()
                .any(|v| v.parse::<SocketAddr>().is_err())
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
pub struct Auxiliary {
    pub id: String,
    pub endpoint: SocketAddr,
    pub relay: SocketAddr,
    pub token_file: PathBuf,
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
    #[serde(default)]
    pub auxiliaries: Vec<Auxiliary>,
}
impl ServerConfig {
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
        if resource.protocol == "internet" {
            if resource.cidr != "0.0.0.0/0"
                || !resource.ports.is_empty()
                || (resource.enabled && !self.bypass.enabled)
            {
                return Err(Error::Invalid("internet_resource_requires_bypass"));
            }
            return Ok(());
        }
        let cidr: Ipv4Net = resource
            .cidr
            .parse()
            .map_err(|_| Error::Invalid("invalid_resource_cidr"))?;
        if cidr.prefix_len() == 0
            || cidr.to_string() != resource.cidr
            || !self
                .local_cidrs
                .iter()
                .any(|lan| lan.contains(&cidr.network()) && lan.prefix_len() <= cidr.prefix_len())
        {
            return Err(Error::Invalid("resource_outside_lan"));
        }
        match resource.protocol.as_str() {
            "icmp" if resource.ports.is_empty() => Ok(()),
            "tcp" | "udp"
                if !resource.ports.is_empty()
                    && resource.ports.len() <= 64
                    && !resource.ports.contains(&0) =>
            {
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
    fn native_profile_fields_and_default_https_candidate() {
        let value = serde_json::json!({"Protocol":3,"ConfigRevision":1,"ID":"native-test","Name":"Test","Origin":"https://example.test:443","Candidates":[{"ID":"lan","Address":"127.0.0.1:443","Kind":"direct"}],"CA":"","GatewayIP":"100.96.0.1"});
        let profile: Profile = serde_json::from_value(value).unwrap();
        profile.validate().unwrap();
        let wire = serde_json::to_value(&profile).unwrap();
        assert_eq!(wire["ID"], "native-test");
        assert_eq!(wire["CA"], "");
        assert!(wire.get("Id").is_none());
    }
}
