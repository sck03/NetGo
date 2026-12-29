//! Build packet matchers once per policy, outside the UDP/TUN loops.
use super::*;
use std::collections::{HashMap, HashSet};

struct Rule {
    net: ipnet::Ipv4Net,
    protocol: u8,
    ports: Vec<u16>,
}

#[derive(Default)]
struct Access {
    internet: bool,
    rules: Vec<Arc<Rule>>,
}
impl Access {
    fn compile<'a>(resources: impl Iterator<Item = (&'a str, &'a str, &'a [u16])>) -> Result<Self> {
        let mut access = Self::default();
        for (protocol, cidr, ports) in resources {
            let protocol = match protocol {
                "internet" => {
                    access.internet = true;
                    continue;
                }
                "icmp" => 1,
                "tcp" => 6,
                "udp" => 17,
                _ => return Err(Error::Invalid("invalid_resource_protocol")),
            };
            let net = cidr
                .parse()
                .map_err(|_| Error::Invalid("invalid_resource_cidr"))?;
            let mut ports = ports.to_vec();
            ports.sort_unstable();
            access.rules.push(Arc::new(Rule {
                net,
                protocol,
                ports,
            }));
        }
        Ok(access)
    }

    fn from_indices(indices: &[usize], rules: &[Self]) -> Result<Self> {
        let mut access = Self::default();
        for &index in indices {
            let rule = rules.get(index).ok_or(Error::Invalid("invalid_resource"))?;
            access.internet |= rule.internet;
            access.rules.extend(rule.rules.iter().cloned());
        }
        Ok(access)
    }

    fn allows(&self, ip: Ipv4Addr, protocol: u8, port: u16) -> bool {
        self.internet
            || self.rules.iter().any(|rule| {
                rule.protocol == protocol
                    && rule.net.contains(&ip)
                    && (protocol == 1 || rule.ports.binary_search(&port).is_ok())
            })
    }
}

type Route = (Ipv4Addr, Ipv4Addr, u16);
enum Scope {
    Client { local: Ipv4Addr, access: Access },
    Gateway(HashMap<Ipv4Addr, (u64, Access)>),
}
pub(super) struct Filter {
    pub(super) gateway: Ipv4Addr,
    pub(super) deadline: u64,
    scope: Scope,
    routes: HashSet<Route>,
}

fn ip(address: &str) -> Result<Ipv4Addr> {
    address
        .parse()
        .map_err(|_| Error::Invalid("invalid_tunnel_address"))
}
fn routes(rows: &[RemoteRoute]) -> Result<HashSet<Route>> {
    rows.iter()
        .map(|r| Ok((ip(&r.controller_ip)?, ip(&r.host_ip)?, r.port)))
        .collect()
}

impl Filter {
    pub(super) fn client(
        local: Ipv4Addr,
        gateway: Ipv4Addr,
        resources: &[Resource],
        remote: &[RemoteRoute],
        deadline: u64,
    ) -> Result<Self> {
        Ok(Self {
            gateway,
            deadline,
            scope: Scope::Client {
                local,
                access: Access::compile(
                    resources
                        .iter()
                        .filter(|r| r.enabled)
                        .map(|r| (r.protocol.as_str(), r.cidr.as_str(), r.ports.as_slice())),
                )?,
            },
            routes: routes(remote)?,
        })
    }

    pub(super) fn gateway(gateway: Ipv4Addr, policy: &NetworkPolicy) -> Result<Self> {
        let mut leases = HashMap::with_capacity(policy.leases.len());
        let wall = now().timestamp_millis();
        let tick = clock::millis();
        let compiled: Vec<_> = policy
            .rules
            .iter()
            .map(|r| {
                Access::compile(std::iter::once((
                    r.protocol.as_str(),
                    r.cidr.as_str(),
                    r.ports.as_slice(),
                )))
            })
            .collect::<Result<_>>()?;
        for lease in &policy.leases {
            let ttl = lease
                .expires_at
                .timestamp_millis()
                .saturating_sub(wall)
                .max(0) as u64;
            if leases
                .insert(
                    ip(&lease.ip)?,
                    (
                        tick.saturating_add(ttl),
                        Access::from_indices(&lease.rules, &compiled)?,
                    ),
                )
                .is_some()
            {
                return Err(Error::Invalid("duplicate_lease"));
            }
        }
        Ok(Self {
            gateway,
            deadline: u64::MAX,
            scope: Scope::Gateway(leases),
            routes: routes(&policy.remote_routes)?,
        })
    }

    pub(super) fn allows(&self, peer: Ipv4Addr, packet: &[u8]) -> bool {
        let at = clock::millis();
        if packet.len() < 20 || packet[0] >> 4 != 4 || at >= self.deadline {
            return false;
        }
        let header = (packet[0] & 15) as usize * 4;
        if header < 20 || packet.len() < header {
            return false;
        }
        let src = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
        let dst = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
        let protocol = packet[9];
        let (source_port, destination_port) =
            if packet.len() >= header + 4 && packet[6] & 0x1f == 0 && packet[7] == 0 {
                (
                    u16::from_be_bytes([packet[header], packet[header + 1]]),
                    u16::from_be_bytes([packet[header + 2], packet[header + 3]]),
                )
            } else {
                (0, 0)
            };
        let remote = || {
            protocol == 6
                && (self.routes.contains(&(src, dst, destination_port))
                    || self.routes.contains(&(dst, src, source_port)))
        };
        match &self.scope {
            Scope::Gateway(leases) => {
                let Some((deadline, access)) = leases.get(&peer) else {
                    return false;
                };
                src == peer
                    && at < *deadline
                    && (access.allows(dst, protocol, destination_port)
                        || remote() && leases.get(&dst).is_some_and(|(expires, _)| at < *expires))
            }
            Scope::Client { local, access } => {
                dst == *local
                    && ((peer == self.gateway && access.allows(src, protocol, source_port))
                        || (peer == src || peer == self.gateway) && remote())
            }
        }
    }
}

#[test]
fn packet_matcher_checks_direction_and_expiry() {
    let local = Ipv4Addr::new(100, 96, 0, 2);
    let gateway = Ipv4Addr::new(100, 96, 0, 1);
    let host = Ipv4Addr::new(100, 96, 0, 3);
    let rule = Resource {
        enabled: true,
        protocol: "tcp".into(),
        cidr: "10.1.0.0/16".into(),
        ports: vec![8443, 443],
        ..Default::default()
    };
    let route = RemoteRoute {
        id: "r".into(),
        controller_ip: local.to_string(),
        host_ip: host.to_string(),
        port: 29990,
    };
    let mut filter = Filter::client(local, gateway, &[rule], &[route], u64::MAX).unwrap();
    let mut packet = [0u8; 24];
    packet[0] = 0x45;
    packet[9] = 6;
    packet[12..16].copy_from_slice(&host.octets());
    packet[16..20].copy_from_slice(&local.octets());
    packet[20..22].copy_from_slice(&29990u16.to_be_bytes());
    assert!(filter.allows(host, &packet));
    assert!(!filter.allows(local, &packet));
    packet[12..16].copy_from_slice(&[10, 1, 0, 2]);
    packet[20..22].copy_from_slice(&443u16.to_be_bytes());
    assert!(filter.allows(gateway, &packet));
    packet[7] = 1;
    assert!(!filter.allows(gateway, &packet));
    packet[7] = 0;
    filter.deadline = 0;
    assert!(!filter.allows(gateway, &packet));
}
