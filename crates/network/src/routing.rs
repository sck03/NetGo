use super::*;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TunSettings {
    pub address: String,
    pub prefix: u8,
    pub routes: Vec<String>,
    pub dns: Vec<String>,
    pub name: String,
}
impl TunSettings {
    pub(super) fn client(plan: &NetworkPlan, control_ip: IpAddr, internet: bool) -> Result<Self> {
        let topology = plan.topology.as_ref().ok_or(Error::Protocol)?;
        let lease = &plan.lease;
        if internet
            && !lease
                .resources
                .iter()
                .any(|r| r.enabled && r.protocol == "internet")
        {
            return Err(Error::Invalid("internet_not_granted"));
        }
        let mut routes: Vec<_> = lease
            .resources
            .iter()
            .filter(|r| r.enabled && (r.protocol != "internet" || internet))
            .map(|r| r.cidr.clone())
            .collect();
        routes.sort();
        routes.dedup();
        routes.push(topology.overlay_cidr.to_string());
        let exclusions: Vec<Ipv4Addr> = topology
            .peers
            .iter()
            .flat_map(|peer| &peer.endpoints)
            .filter_map(|address| address.parse::<SocketAddr>().ok().map(|v| v.ip()))
            .chain(topology.relays.iter().map(|relay| relay.address.ip()))
            .chain([control_ip])
            .filter_map(|ip| match ip {
                IpAddr::V4(ip) => Some(ip),
                _ => None,
            })
            .collect();
        let routes = exclude_routes(routes, exclusions)?;
        let prefix = topology.overlay_cidr.prefix_len();
        Ok(Self {
            address: lease.ip.clone(),
            prefix,
            routes,
            dns: if internet {
                topology.dns.clone()
            } else {
                vec![]
            },
            name: "NetGo".into(),
        })
    }
}

#[async_trait]
pub trait TunFactory: Send + Sync {
    /// Allocate the device. Native VPN services may configure it atomically here.
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>>;
    /// Apply additional OS configuration after Network owns the device. Retain
    /// only owned or partially applied changes in settings, including on failure.
    async fn configure(&self, settings: &mut TunSettings, device: &AsyncDevice) -> Result<()>;
    /// Remove owned configuration, retaining unfinished operations in settings
    /// when cleanup fails so the same live device can be retried safely.
    async fn close(&self, settings: &mut TunSettings, device: &AsyncDevice) -> Result<()>;
    fn protect_socket(&self, _fd: i32) -> Result<()> {
        Ok(())
    }
}
pub struct NativeTun;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod native;

#[async_trait]
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl TunFactory for NativeTun {
    async fn open(&self, _settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        Err(Error::Invalid("platform_vpn_descriptor_required"))
    }
    async fn configure(&self, _settings: &mut TunSettings, _device: &AsyncDevice) -> Result<()> {
        Ok(())
    }
    async fn close(&self, _settings: &mut TunSettings, _device: &AsyncDevice) -> Result<()> {
        Ok(())
    }
}
// Split each prefix once along the sorted exclusion set. Repeatedly walking all
// previously generated subnets makes a full tunnel quadratic in peer count.
fn exclude_routes(routes: Vec<String>, mut addresses: Vec<Ipv4Addr>) -> Result<Vec<String>> {
    fn subtract(net: ipnet::Ipv4Net, addresses: &[Ipv4Addr], output: &mut Vec<String>) {
        if addresses.is_empty() {
            output.push(net.to_string());
            return;
        }
        if net.prefix_len() == 32 {
            return;
        }
        let bits = net.prefix_len() + 1;
        let first = ipnet::Ipv4Net::new(net.network(), bits).expect("subnet");
        let second = ipnet::Ipv4Net::new(
            Ipv4Addr::from(u32::from(net.network()) + (1u32 << (32 - bits))),
            bits,
        )
        .expect("subnet");
        let middle = addresses.partition_point(|address| *address < second.network());
        subtract(first, &addresses[..middle], output);
        subtract(second, &addresses[middle..], output);
    }
    addresses.sort_unstable();
    addresses.dedup();
    let mut output = Vec::new();
    for route in routes {
        let net: ipnet::Ipv4Net = route.parse().map_err(|_| Error::Invalid("invalid_route"))?;
        let start = addresses.partition_point(|address| *address < net.network());
        let end = addresses.partition_point(|address| *address <= net.broadcast());
        subtract(net, &addresses[start..end], &mut output);
    }
    output.sort_unstable();
    output.dedup();
    Ok(output)
}

#[test]
fn routes_exclude_only_the_control_and_transport_endpoints() {
    let control = Ipv4Addr::new(192, 0, 2, 13);
    let relay = Ipv4Addr::new(203, 0, 113, 1);
    let excluded = vec![
        relay,
        control,
        relay,
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::BROADCAST,
    ];
    let routes = exclude_routes(vec!["0.0.0.0/0".into()], excluded.clone()).unwrap();
    let nets: Vec<ipnet::Ipv4Net> = routes.iter().map(|v| v.parse().unwrap()).collect();
    for addr in excluded {
        assert!(!nets.iter().any(|net| net.contains(&addr)));
    }
    let routed: u64 = nets.iter().map(|net| 1u64 << (32 - net.prefix_len())).sum();
    assert_eq!(routed, (1u64 << 32) - 4);
    assert_eq!(
        exclude_routes(vec!["10.0.0.0/8".into()], vec![control, relay]).unwrap(),
        ["10.0.0.0/8"]
    );
}
