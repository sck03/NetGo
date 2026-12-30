//! Generate a single atomic nft batch. A deadline refresh preserves the rule
//! table and updates only the expiring address set. Never skip the network filter.
use netgo_domain::{Error, NetworkPolicy, Result, ServerConfig, now};
use std::net::Ipv4Addr;

fn same_rules(a: &NetworkPolicy, b: &NetworkPolicy) -> bool {
    a.rules == b.rules
        && a.remote_routes == b.remote_routes
        && a.leases.len() == b.leases.len()
        && a.leases
            .iter()
            .zip(&b.leases)
            .all(|(x, y)| x.ip == y.ip && x.rules == y.rules)
}

pub fn update(
    config: &ServerConfig,
    policy: &NetworkPolicy,
    installed: Option<&NetworkPolicy>,
) -> Result<Option<String>> {
    policy.validate_capacity()?;
    let refresh = installed.filter(|old| same_rules(old, policy));
    if refresh.is_some_and(|old| old.leases == policy.leases) {
        return Ok(None);
    }

    let at = now();
    let mut members = Vec::with_capacity(policy.leases.len());
    let mut sources = vec![Vec::new(); policy.rules.len()];
    for lease in &policy.leases {
        let ip: Ipv4Addr = lease
            .ip
            .parse()
            .map_err(|_| Error::Invalid("invalid_lease_ip"))?;
        if !config.overlay_cidr.contains(&ip) {
            return Err(Error::Invalid("lease_outside_overlay"));
        }
        let ms = (lease.expires_at - at).num_milliseconds();
        if ms > 0 {
            members.push(format!("{ip} timeout {}ms", ms.min(120_000)));
        }
        if refresh.is_none() {
            for &index in &lease.rules {
                sources
                    .get_mut(index)
                    .ok_or(Error::Invalid("invalid_resource"))?
                    .push(ip);
            }
        }
    }
    if refresh.is_some() {
        let mut batch = String::from("flush set inet netgo leased4\n");
        if !members.is_empty() {
            batch.push_str(&format!(
                "add element inet netgo leased4 {{ {} }}\n",
                members.join(", ")
            ));
        }
        return Ok(Some(batch));
    }
    let elements = if members.is_empty() {
        String::new()
    } else {
        format!("elements = {{ {} }};", members.join(", "))
    };
    let mut rules = Vec::new();
    let mut internet = Vec::new();
    for (rule, ips) in policy.rules.iter().zip(sources) {
        config.validate_access(&rule.cidr, &rule.protocol, &rule.ports, true)?;
        if ips.is_empty() {
            continue;
        }
        let addresses = ips
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let target = match rule.protocol.as_str() {
            "internet" => {
                internet.extend(ips);
                String::new()
            }
            "icmp" => format!("ip daddr {} ip protocol icmp ", rule.cidr),
            "tcp" | "udp" => format!(
                "ip daddr {} {} dport {{ {} }} ",
                rule.cidr,
                rule.protocol,
                rule.ports
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            _ => return Err(Error::Invalid("invalid_resource_protocol")),
        };
        rules.push(format!(
            "iifname \"{}\" ip saddr {{ {addresses} }} {target}accept",
            config.interface
        ));
    }
    for remote in &policy.remote_routes {
        let controller: std::net::Ipv4Addr = remote
            .controller_ip
            .parse()
            .map_err(|_| Error::Invalid("invalid_remote_route"))?;
        let host: std::net::Ipv4Addr = remote
            .host_ip
            .parse()
            .map_err(|_| Error::Invalid("invalid_remote_route"))?;
        if !config.overlay_cidr.contains(&controller)
            || !config.overlay_cidr.contains(&host)
            || remote.port < 1024
        {
            return Err(Error::Invalid("invalid_remote_route"));
        }
        rules.push(format!(
            "iifname \"{}\" ip saddr {controller} ip daddr {host} tcp dport {} accept",
            config.interface, remote.port
        ));
    }
    let bypass = if config.bypass.enabled && !internet.is_empty() {
        format!(
            "chain mark {{ type filter hook prerouting priority mangle; policy accept; iifname \"{}\" ip saddr {{ {} }} meta mark set 51820; }}",
            config.interface,
            internet
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        String::new()
    };
    // Replace the owned table atomically, including named sets. A table
    // flush alone can leave old timeout elements in the leased set.
    Ok(Some(format!(
        "add table inet netgo\ndelete table inet netgo\ntable inet netgo {{\nchain ownership {{ comment \"netgo:{}\"; }}\nset leased4 {{ type ipv4_addr; flags timeout; {elements} }}\nchain forward {{ type filter hook forward priority -10; policy accept;\niifname \"{}\" ip saddr != @leased4 drop\niifname \"{}\" ct state established,related accept\n{}\niifname \"{}\" drop\n}}\nchain nat {{ type nat hook postrouting priority srcnat; policy accept; ip saddr {} oifname \"{}\" masquerade; }}\n{bypass}\n}}\n",
        config.site.id,
        config.interface,
        config.interface,
        rules.join("\n"),
        config.interface,
        config.overlay_cidr,
        config.lan_interface
    )))
}
