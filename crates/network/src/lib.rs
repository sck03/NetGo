//! Rust WireGuard data plane. OS TUN and route ownership are injected at the platform boundary.
pub mod relay;
/// Capacity for one datagram. Independent of interface MTU and stream length.
pub const MAX_DATAGRAM_BYTES: usize = 64 * 1024;
use relay::write as relay_write;
#[cfg(test)]
mod tests;
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use boringtun::{
    noise::{Tunn, TunnResult},
    x25519::{PublicKey, StaticSecret},
};
use netgo_domain::*;
pub use netgo_platform::{clock, runtime};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::{net::UdpSocket, sync::watch, task::JoinHandle};
use tun_rs::AsyncDevice;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TunSettings {
    pub address: String,
    pub prefix: u8,
    pub routes: Vec<String>,
    pub dns: Vec<String>,
    pub name: String,
}
#[async_trait]
pub trait TunFactory: Send + Sync {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>>;
    async fn close(&self, settings: &TunSettings, device: &AsyncDevice) -> Result<()>;
    fn protect_socket(&self, _fd: i32) -> Result<()> {
        Ok(())
    }
}
pub struct NativeTun;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn run(command: &str, args: &[String]) -> Result<()> {
    let output = std::process::Command::new(command).args(args).output()?;
    if !output.status.success() {
        return Err(Error::Platform(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(())
}
#[async_trait]
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl TunFactory for NativeTun {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        let settings = settings.clone();
        tokio::task::spawn_blocking(move||{
            let mut builder=tun_rs::DeviceBuilder::new().ipv4(settings.address.as_str(),settings.prefix,None).mtu(1280);
            #[cfg(any(windows,target_os="linux"))] {builder=builder.name(&settings.name);}
            let device=Arc::new(builder.build_async()?);let name=device.name()?;
            for route in &settings.routes {
                let _:ipnet::Ipv4Net=route.parse().map_err(|_|Error::Invalid("invalid_route"))?;
                #[cfg(target_os="linux")] {
                    let existing=std::process::Command::new("ip").args(["-j","route","show",route]).output()?;
                    let routes:Value=serde_json::from_slice(&existing.stdout).unwrap_or_else(|_|serde_json::json!([]));
                    if routes.as_array().is_some_and(|rows|rows.iter().any(|r|r["dev"].as_str()!=Some(&name))) {return Err(Error::Invalid("route_conflict"));}
                    run("ip",&["route".into(),"replace".into(),route.clone(),"dev".into(),name.clone(),"metric".into(),"51820".into()])?;
                }
                #[cfg(windows)] {run("netsh",&["interface".into(),"ipv4".into(),"add".into(),"route".into(),format!("prefix={route}"),format!("interface={name}"),"store=active".into(),"metric=51820".into()])?;}
                #[cfg(target_os="macos")] {run("route",&["-n".into(),"add".into(),"-net".into(),route.clone(),"-interface".into(),name.clone()])?;}
            }
            if !settings.dns.is_empty(){for server in &settings.dns{let _:IpAddr=server.parse().map_err(|_|Error::Invalid("invalid_dns"))?;}
                #[cfg(target_os="linux")] {let mut args=vec!["dns".into(),name.clone()];args.extend(settings.dns.clone());run("resolvectl",&args)?;run("resolvectl",&["domain".into(),name.clone(),"~.".into()])?;}
                #[cfg(windows)] {for (index,server) in settings.dns.iter().enumerate(){run("netsh",&["interface".into(),"ipv4".into(),if index==0{"set"}else{"add"}.into(),"dnsservers".into(),format!("name={name}"),if index==0{"source=static"}else{""}.into(),format!("address={server}"),"validate=no".into()].into_iter().filter(|v|!v.is_empty()).collect::<Vec<_>>())?;}}
                #[cfg(target_os="macos")] {use std::io::Write;let mut command=std::process::Command::new("scutil").stdin(std::process::Stdio::piped()).spawn()?;command.stdin.take().ok_or(Error::Platform("dns input unavailable".into()))?.write_all(format!("d.init\nd.add ServerAddresses * {}\nd.add SupplementalMatchDomains *\nset State:/Network/Service/{name}/DNS\nquit\n",settings.dns.join(" ")).as_bytes())?;if !command.wait()?.success(){return Err(Error::Platform("dns configuration failed".into()));}}
            }
            Ok::<_,Error>(device)
        }).await.map_err(|e|Error::Platform(e.to_string()))?
    }
    async fn close(&self, settings: &TunSettings, device: &AsyncDevice) -> Result<()> {
        let name = device.name()?;
        #[cfg(target_os = "linux")]
        if !settings.dns.is_empty() {
            let _ = run("resolvectl", &["revert".into(), name.clone()]);
        }
        #[cfg(target_os = "macos")]
        if !settings.dns.is_empty() {
            use std::io::Write;
            let mut command = std::process::Command::new("scutil")
                .stdin(std::process::Stdio::piped())
                .spawn()?;
            if let Some(mut input) = command.stdin.take() {
                input.write_all(
                    format!("remove State:/Network/Service/{name}/DNS\nquit\n").as_bytes(),
                )?;
            }
            let _ = command.wait();
        }
        for route in &settings.routes {
            #[cfg(target_os = "linux")]
            {
                let _ = run(
                    "ip",
                    &[
                        "route".into(),
                        "del".into(),
                        route.clone(),
                        "dev".into(),
                        name.clone(),
                        "metric".into(),
                        "51820".into(),
                    ],
                );
            }
            #[cfg(windows)]
            {
                let _ = run(
                    "netsh",
                    &[
                        "interface".into(),
                        "ipv4".into(),
                        "delete".into(),
                        "route".into(),
                        format!("prefix={route}"),
                        format!("interface={name}"),
                        "store=active".into(),
                    ],
                );
            }
            #[cfg(target_os = "macos")]
            {
                let _ = run(
                    "route",
                    &[
                        "-n".into(),
                        "delete".into(),
                        "-net".into(),
                        route.clone(),
                        "-interface".into(),
                        name.clone(),
                    ],
                );
            }
        }
        Ok(())
    }
}
#[async_trait]
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl TunFactory for NativeTun {
    async fn open(&self, _settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        Err(Error::Invalid("platform_vpn_descriptor_required"))
    }
    async fn close(&self, _settings: &TunSettings, _device: &AsyncDevice) -> Result<()> {
        Ok(())
    }
}
pub struct DescriptorTun {
    pub configure: Arc<dyn Fn(&TunSettings) -> Result<i32> + Send + Sync>,
}
#[async_trait]
impl TunFactory for DescriptorTun {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        #[cfg(unix)]
        {
            let descriptor = (self.configure)(settings)?;
            if descriptor < 0 {
                return Err(Error::Invalid("invalid_tun_descriptor"));
            }
            // SAFETY: the native VpnService/provider transfers ownership of a configured descriptor.
            return Ok(Arc::new(unsafe { AsyncDevice::from_fd(descriptor)? }));
        }
        #[cfg(not(unix))]
        {
            let _ = settings;
            Err(Error::Invalid("mobile_tun_requires_unix"))
        }
    }
    async fn close(&self, _settings: &TunSettings, _device: &AsyncDevice) -> Result<()> {
        Ok(())
    }
}
struct PeerTunnel {
    index: u32,
    peer: Peer,
    tunnel: Mutex<Tunn>,
    endpoint: Mutex<SocketAddr>,
    started: std::sync::atomic::AtomicBool,
    last_rx: std::sync::atomic::AtomicU64,
}
#[derive(Clone, Default)]
struct RelayPlan {
    endpoints: Vec<RelayEndpoint>,
    token: Option<RelayToken>,
    gateway: String,
}
#[derive(Clone)]
struct Filter {
    local: Ipv4Addr,
    gateway: Ipv4Addr,
    resources: Vec<Resource>,
    routes: Vec<RemoteRoute>,
    deadline: u64,
    is_gateway: bool,
    leases: Vec<Lease>,
}
impl Filter {
    fn allows(&self, peer: &Peer, packet: &[u8]) -> bool {
        if packet.len() < 20 || packet[0] >> 4 != 4 || crate::clock::millis() >= self.deadline {
            return false;
        }
        let header = (packet[0] & 15) as usize * 4;
        if header < 20 || packet.len() < header {
            return false;
        }
        let source = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
        let destination = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
        let protocol = packet[9];
        let ports = if packet.len() >= header + 4 {
            (
                u16::from_be_bytes([packet[header], packet[header + 1]]),
                u16::from_be_bytes([packet[header + 2], packet[header + 3]]),
            )
        } else {
            (0, 0)
        };
        if self.is_gateway {
            if source.to_string() != peer.ip {
                return false;
            }
            return self.leases.iter().any(|lease| {
                lease.ip == peer.ip
                    && lease.expires_at > now()
                    && lease
                        .resources
                        .iter()
                        .any(|resource| resource_allows(resource, destination, protocol, ports.1))
            }) || self.routes.iter().any(|route| {
                route.controller_ip == source.to_string()
                    && route.host_ip == destination.to_string()
                    && protocol == 6
                    && route.port == ports.1
            });
        }
        if destination != self.local {
            return false;
        }
        if peer.ip == self.gateway.to_string()
            && (self
                .resources
                .iter()
                .any(|resource| resource_allows(resource, source, protocol, ports.0))
                || protocol == 6 && (ports.0 == 29990 || ports.1 == 29990))
        {
            return true;
        }
        if source.to_string() != peer.ip {
            return false;
        }
        self.routes.iter().any(|route| {
            protocol == 6
                && ((route.controller_ip == source.to_string()
                    && route.host_ip == destination.to_string()
                    && route.port == ports.1)
                    || (route.host_ip == source.to_string()
                        && route.controller_ip == destination.to_string()
                        && route.port == ports.0))
        })
    }
}
fn resource_allows(resource: &Resource, address: Ipv4Addr, protocol: u8, port: u16) -> bool {
    if !resource.enabled {
        return false;
    }
    if resource.protocol == "internet" {
        return true;
    }
    if !resource
        .cidr
        .parse::<ipnet::Ipv4Net>()
        .is_ok_and(|net| net.contains(&address))
    {
        return false;
    }
    match resource.protocol.as_str() {
        "icmp" => protocol == 1,
        "tcp" => protocol == 6 && resource.ports.contains(&port),
        "udp" => protocol == 17 && resource.ports.contains(&port),
        _ => false,
    }
}
#[derive(Default)]
struct Counters {
    rx: std::sync::atomic::AtomicU64,
    tx: std::sync::atomic::AtomicU64,
}
// Replace the entire immutable routing snapshot after validating a plan.
#[derive(Default)]
struct PeerTable {
    by_index: BTreeMap<u32, Arc<PeerTunnel>>,
    by_id: BTreeMap<String, Arc<PeerTunnel>>,
    by_ip: BTreeMap<Ipv4Addr, Arc<PeerTunnel>>,
}
type PeerState = Arc<RwLock<Arc<PeerTable>>>;
pub struct Network {
    secret: [u8; 32],
    socket: Arc<UdpSocket>,
    peers: PeerState,
    filter: Arc<RwLock<Option<Filter>>>,
    stop: Option<watch::Sender<bool>>,
    tasks: Vec<JoinHandle<()>>,
    device: Option<Arc<AsyncDevice>>,
    factory: Option<Arc<dyn TunFactory>>,
    settings: Option<TunSettings>,
    relay: watch::Sender<RelayPlan>,
    next_peer: std::sync::atomic::AtomicU32,
    counters: Arc<Counters>,
    probes: Arc<Mutex<BTreeMap<[u8; 12], tokio::sync::oneshot::Sender<SocketAddr>>>>,
}
pub fn public_key(secret: [u8; 32]) -> String {
    STANDARD.encode(PublicKey::from(&StaticSecret::from(secret)).as_bytes())
}
pub fn wireguard_key(value: &str) -> Result<[u8; 32]> {
    let key: [u8; 32] = STANDARD
        .decode(value)
        .map_err(|_| Error::Invalid("invalid_wireguard_key"))?
        .try_into()
        .map_err(|_| Error::Invalid("invalid_wireguard_key"))?;
    if STANDARD.encode(key) != value
        || StaticSecret::from([9; 32])
            .diffie_hellman(&PublicKey::from(key))
            .as_bytes()
            == &[0; 32]
    {
        return Err(Error::Invalid("invalid_wireguard_key"));
    }
    Ok(key)
}
fn socket(port: u16) -> Result<UdpSocket> {
    let socket = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )?;
    socket.set_only_v6(false)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from(([0u16; 8], port)).into())?;
    Ok(UdpSocket::from_std(socket.into())?)
}
async fn send(socket: &UdpSocket, bytes: &[u8], address: SocketAddr) -> std::io::Result<usize> {
    let address = match address {
        SocketAddr::V4(v) if socket.local_addr()?.is_ipv6() => {
            SocketAddr::new(v.ip().to_ipv6_mapped().into(), v.port())
        }
        v => v,
    };
    socket.send_to(bytes, address).await
}
fn unmap(address: SocketAddr) -> SocketAddr {
    match address {
        SocketAddr::V6(v) => v
            .ip()
            .to_ipv4_mapped()
            .map(|ip| SocketAddr::new(ip.into(), v.port()))
            .unwrap_or(address),
        _ => address,
    }
}
impl Network {
    pub async fn prepare(secret: [u8; 32]) -> Result<Self> {
        let (relay, _) = watch::channel(RelayPlan::default());
        Ok(Self {
            secret,
            socket: Arc::new(socket(0)?),
            peers: PeerState::default(),
            filter: Arc::new(RwLock::new(None)),
            stop: None,
            tasks: vec![],
            device: None,
            factory: None,
            settings: None,
            relay,
            next_peer: std::sync::atomic::AtomicU32::new(1),
            counters: Arc::new(Counters::default()),
            probes: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }
    pub fn public_key(&self) -> String {
        public_key(self.secret)
    }
    pub async fn endpoints(&self, target: IpAddr) -> Result<Vec<String>> {
        let route = std::net::UdpSocket::bind(if target.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })?;
        route.connect(SocketAddr::new(target, 18500))?;
        let mut endpoints = vec![
            SocketAddr::new(route.local_addr()?.ip(), self.socket.local_addr()?.port()).to_string(),
        ];
        let transaction = netgo_domain::crypto::random_bytes::<12>();
        let mut request = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
        request.extend_from_slice(&transaction);
        let server = SocketAddr::new(target, 18500);
        if self.stop.is_some() {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.probes
                .lock()
                .map_err(|_| Error::Conflict)?
                .insert(transaction, tx);
            let _ = send(&self.socket, &request, server).await;
            if let Ok(Ok(mapped)) = tokio::time::timeout(Duration::from_millis(800), rx).await {
                endpoints.push(mapped.to_string());
            }
            self.probes
                .lock()
                .map_err(|_| Error::Conflict)?
                .remove(&transaction);
        } else {
            let _ = send(&self.socket, &request, server).await;
            let mut bytes = [0; 128];
            if let Ok(Ok((length, address))) = tokio::time::timeout(
                Duration::from_millis(800),
                self.socket.recv_from(&mut bytes),
            )
            .await
            {
                if unmap(address) == server {
                    if let Some((id, mapped)) = stun_mapped(&bytes[..length]) {
                        if id == transaction {
                            endpoints.push(mapped.to_string());
                        }
                    }
                }
            }
        }
        endpoints.sort();
        endpoints.dedup();
        Ok(endpoints)
    }
    pub fn protect(&self, factory: &dyn TunFactory) -> Result<()> {
        let _ = factory;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            factory.protect_socket(self.socket.as_raw_fd())?;
        }
        Ok(())
    }
    pub fn stats(&self) -> (u64, u64, String) {
        use std::sync::atomic::Ordering;
        let relay = self.peers.read().ok().is_some_and(|p| {
            p.by_id.values().any(|peer| {
                peer.endpoint
                    .lock()
                    .ok()
                    .is_some_and(|a| a.ip().is_loopback())
            })
        });
        (
            self.counters.rx.load(Ordering::Relaxed),
            self.counters.tx.load(Ordering::Relaxed),
            if relay { "relay" } else { "direct" }.into(),
        )
    }
    pub async fn start(
        &mut self,
        profile: &Profile,
        lease: &Lease,
        plan: &Value,
        internet: bool,
        factory: Arc<dyn TunFactory>,
    ) -> Result<()> {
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
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            factory.protect_socket(self.socket.as_raw_fd())?;
        }
        if let Some(overlay) = plan["overlay_cidr"].as_str() {
            routes.push(overlay.into());
        }
        let exclusions: Vec<Ipv4Addr> = plan["peers"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|peer| peer["endpoints"].as_array().into_iter().flatten())
            .filter_map(|address| {
                address
                    .as_str()?
                    .parse::<SocketAddr>()
                    .ok()?
                    .ip()
                    .to_string()
                    .parse()
                    .ok()
            })
            .chain(plan["control_ip"].as_str().and_then(|v| v.parse().ok()))
            .collect();
        let routes = exclude_routes(routes, &exclusions)?;
        let prefix = plan["overlay_cidr"]
            .as_str()
            .and_then(|v| v.parse::<ipnet::Ipv4Net>().ok())
            .map(|v| v.prefix_len())
            .unwrap_or(16);
        let settings = TunSettings {
            address: lease.ip.clone(),
            prefix,
            routes,
            dns: if internet {
                serde_json::from_value(plan["dns"].clone())
                    .unwrap_or_else(|_| profile.internet_dns.clone())
            } else {
                vec![]
            },
            name: "NetGo".into(),
        };
        let device = factory.open(&settings).await?;
        self.factory = Some(factory);
        self.settings = Some(settings);
        self.device = Some(device.clone());
        if let Err(error) = self.update(plan).await {
            let _ = self.stop().await;
            return Err(error);
        }
        self.launch(device);
        Ok(())
    }
    pub async fn update(&mut self, plan: &Value) -> Result<()> {
        self.relay.send_replace(RelayPlan {
            endpoints: serde_json::from_value(plan["relays"].clone()).unwrap_or_default(),
            token: serde_json::from_value(plan["relay_ticket"].clone()).ok(),
            gateway: plan["gateway"].as_str().unwrap_or("").into(),
        });
        let peers: Vec<Peer> = serde_json::from_value(plan["peers"].clone())?;
        let lease: Lease = serde_json::from_value(plan["lease"].clone())?;
        let local: Ipv4Addr = lease
            .ip
            .parse()
            .map_err(|_| Error::Invalid("invalid_tunnel_address"))?;
        let gateway: Ipv4Addr = plan["gateway"]
            .as_str()
            .unwrap_or("")
            .parse()
            .map_err(|_| Error::Invalid("invalid_gateway"))?;
        let routes: Vec<RemoteRoute> =
            serde_json::from_value(plan["remote_routes"].clone()).unwrap_or_default();
        let server = plan["server_unix_ms"]
            .as_i64()
            .unwrap_or_else(|| now().timestamp_millis());
        let deadline = crate::clock::millis().saturating_add(
            lease
                .expires_at
                .timestamp_millis()
                .saturating_sub(server)
                .max(0) as u64,
        );
        *self
            .filter
            .write()
            .map_err(|_| Error::Platform("network filter poisoned".into()))? = Some(Filter {
            local,
            gateway,
            resources: lease.resources,
            routes,
            deadline,
            is_gateway: false,
            leases: vec![],
        });
        self.sync_peers(peers, &local.to_string())
    }
    fn sync_peers(&self, peers: Vec<Peer>, local: &str) -> Result<()> {
        let previous = self
            .peers
            .read()
            .map_err(|_| Error::Platform("peer state poisoned".into()))?
            .clone();
        let mut next = PeerTable::default();
        for peer in peers {
            if peer.ip == local {
                continue;
            }
            let Some(endpoint) = peer
                .endpoints
                .iter()
                .find_map(|v| v.parse::<SocketAddr>().ok())
            else {
                continue;
            };
            let ip = peer
                .ip
                .parse::<Ipv4Addr>()
                .map_err(|_| Error::Invalid("invalid_peer_ip"))?;
            if next.by_ip.contains_key(&ip) || next.by_id.contains_key(&peer.id) {
                return Err(Error::Invalid("duplicate_peer"));
            }
            if let Some(existing) = previous.by_id.get(&peer.id) {
                if existing.peer.public_key == peer.public_key
                    && existing.peer.ip == peer.ip
                    && existing.peer.endpoints == peer.endpoints
                {
                    next.by_index.insert(existing.index, existing.clone());
                    next.by_ip.insert(ip, existing.clone());
                    next.by_id.insert(peer.id, existing.clone());
                    continue;
                }
            }
            let index = self
                .next_peer
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if index > 0x00ff_ffff {
                return Err(Error::Capacity("peer_index_exhausted"));
            }
            let tunnel = Tunn::new(
                StaticSecret::from(self.secret),
                PublicKey::from(wireguard_key(&peer.public_key)?),
                None,
                Some(25),
                index,
                None,
            );
            let tunnel = Arc::new(PeerTunnel {
                index,
                peer,
                tunnel: Mutex::new(tunnel),
                endpoint: Mutex::new(endpoint),
                started: std::sync::atomic::AtomicBool::new(false),
                last_rx: std::sync::atomic::AtomicU64::new(0),
            });
            next.by_index.insert(index, tunnel.clone());
            next.by_id.insert(tunnel.peer.id.clone(), tunnel.clone());
            next.by_ip.insert(ip, tunnel);
        }
        *self
            .peers
            .write()
            .map_err(|_| Error::Platform("peer state poisoned".into()))? = Arc::new(next);
        Ok(())
    }
    fn launch(&mut self, device: Arc<AsyncDevice>) {
        let (stop, stopped) = watch::channel(false);
        self.stop = Some(stop);
        let socket = self.socket.clone();
        let peers = self.peers.clone();
        let filter = self.filter.clone();
        let mut cancel = stopped.clone();
        let inbound = device.clone();
        let probes = self.probes.clone();
        let counters = self.counters.clone();
        self.tasks.push(crate::runtime().spawn(async move {
            let mut input=vec![0u8;MAX_DATAGRAM_BYTES];let mut output=vec![0;MAX_DATAGRAM_BYTES];loop {let received=tokio::select! {_=cancel.changed()=>break,result=socket.recv_from(&mut input)=>result};
                let Ok((length,address))=received else {break};let address=unmap(address);
                if let Some((id,mapped))=stun_mapped(&input[..length]){if let Ok(mut probes)=probes.lock(){if let Some(tx)=probes.remove(&id){let _=tx.send(mapped);}}continue;}
                if let Some(reply)=stun_reply(&input[..length],address) {let _=send(&socket,&reply,address).await;continue;}
let Ok(candidates)=peers.read().map(|table|table.clone()) else {break;};
// BoringTun reserves eight receiver-index bits for its session.
            // This is a hint only. The tunnel always validates the packet.
            let hint = if length >= 8 && input[..4] == [4,0,0,0] {
                let receiver = u32::from_le_bytes([input[4],input[5],input[6],input[7]]);
                candidates.by_index.get(&(receiver >> 8))
            } else { None };
            for peer in hint.into_iter().chain(candidates.by_id.values().filter(|p| hint.is_none_or(|h| h.index != p.index))) {
                    let action={let Ok(mut tunnel)=peer.tunnel.lock() else {continue};match tunnel.decapsulate(Some(address.ip()),&input[..length],&mut output) {
TunnResult::WriteToNetwork(bytes)=>Some((0,&*bytes)),TunnResult::WriteToTunnelV4(bytes,_)=>Some((1,&*bytes)),TunnResult::Done=>Some((2,&[][..])),_=>None}};
                    let Some((kind,bytes))=action else {continue};peer.last_rx.store(crate::clock::millis(),std::sync::atomic::Ordering::Release);if let Ok(mut endpoint)=peer.endpoint.lock(){*endpoint=address;}
                    if kind==0 {let _=send(&socket,bytes,address).await;}else if kind==1 && filter.read().ok().and_then(|v|v.as_ref().map(|f|f.allows(&peer.peer,bytes))).unwrap_or(false){if let Ok(length)=inbound.send(bytes).await{counters.rx.fetch_add(length as u64,std::sync::atomic::Ordering::Relaxed);}}
                    loop {let pending={let Ok(mut tunnel)=peer.tunnel.lock() else {break};match tunnel.decapsulate(None,&[],&mut output){TunnResult::WriteToNetwork(bytes)=>Some(bytes),_=>None}};
                        if let Some(bytes)=pending {let _=send(&socket,bytes,address).await;}else{break;}}
                    break;
                }
            }
        }));
        let socket = self.socket.clone();
        let peers = self.peers.clone();
        let filter = self.filter.clone();
        let mut cancel = stopped.clone();
        let counters = self.counters.clone();
        self.tasks.push(crate::runtime().spawn(async move {
            let mut packet=vec![0u8;MAX_DATAGRAM_BYTES];let mut output=vec![0;MAX_DATAGRAM_BYTES];loop {let received=tokio::select! {_=cancel.changed()=>break,result=device.recv(&mut packet)=>result};let Ok(length)=received else {break};
if length<20 || length + 32 > output.len() || packet[0]>>4!=4 {continue;}
let destination=Ipv4Addr::new(packet[16],packet[17],packet[18],packet[19]);
let gateway=filter.read().ok().and_then(|f|f.as_ref().map(|f|f.gateway));
let peer=peers.read().ok().and_then(|table|table.by_ip.get(&destination).or_else(||table.by_ip.get(&gateway?)).cloned());
                let Some(peer)=peer else {continue};let bytes={let Ok(mut tunnel)=peer.tunnel.lock() else {continue};match tunnel.encapsulate(&packet[..length],&mut output){TunnResult::WriteToNetwork(bytes)=>Some(bytes),_=>None}};
                if let Some(bytes)=bytes {let endpoint=peer.endpoint.lock().ok().map(|v|*v);if let Some(endpoint)=endpoint {if send(&socket,bytes,endpoint).await.is_ok(){counters.tx.fetch_add(length as u64,std::sync::atomic::Ordering::Relaxed);}}}
            }
        }));
        let socket = self.socket.clone();
        let peers = self.peers.clone();
        let mut cancel = stopped.clone();
        self.tasks.push(crate::runtime().spawn(async move {
            let mut ticker=tokio::time::interval(Duration::from_millis(250));let mut output=vec![0;512];loop {tokio::select! {_=cancel.changed()=>break,_=ticker.tick()=>{
let Ok(snapshot)=peers.read().map(|table|table.clone()) else {break;};
                for peer in snapshot.by_id.values() {let bytes={let Ok(mut tunnel)=peer.tunnel.lock() else {continue};let result=if !peer.started.swap(true,std::sync::atomic::Ordering::Relaxed){tunnel.encapsulate(&[],&mut output)}else{tunnel.update_timers(&mut output)};match result {TunnResult::WriteToNetwork(bytes)=>Some(bytes),_=>None}};
                    if let Some(bytes)=bytes {let endpoint=peer.endpoint.lock().ok().map(|v|*v);if let Some(endpoint)=endpoint {let _=send(&socket,bytes,endpoint).await;}}
                }
            }}}
        }));
        if let Some(factory) = self.factory.clone() {
            let peers = self.peers.clone();
            let address = SocketAddr::from((
                [127, 0, 0, 1],
                self.socket.local_addr().map(|v| v.port()).unwrap_or(0),
            ));
            let relay = self.relay.subscribe();
            self.tasks.push(crate::runtime().spawn(async move {
                relay_worker(peers, address, relay, stopped, factory).await;
            }));
        }
    }
    pub async fn gateway(secret: [u8; 32], config: &ServerConfig) -> Result<Self> {
        let mut node = Self::prepare(secret).await?;
        let port = config
            .site
            .gateway_candidates
            .first()
            .and_then(|v| v.parse::<SocketAddr>().ok())
            .map(|v| v.port())
            .unwrap_or(18500);
        node.socket = Arc::new(socket(port)?);
        let settings = TunSettings {
            address: config.site.gateway_ip.clone(),
            prefix: config.overlay_cidr.prefix_len(),
            routes: vec![],
            dns: vec![],
            name: config.interface.clone(),
        };
        let factory: Arc<dyn TunFactory> = Arc::new(NativeTun);
        let device = factory.open(&settings).await?;
        node.factory = Some(factory);
        node.settings = Some(settings);
        node.device = Some(device.clone());
        node.launch(device);
        Ok(node)
    }
    pub fn gateway_policy(&mut self, policy: &NetworkPolicy, gateway: &str) -> Result<()> {
        let address: Ipv4Addr = gateway
            .parse()
            .map_err(|_| Error::Invalid("invalid_gateway"))?;
        *self
            .filter
            .write()
            .map_err(|_| Error::Platform("network filter poisoned".into()))? = Some(Filter {
            local: address,
            gateway: address,
            resources: vec![],
            routes: policy.remote_routes.clone(),
            deadline: u64::MAX,
            is_gateway: true,
            leases: policy.leases.clone(),
        });
        self.sync_peers(policy.peers.clone(), gateway)
    }
    pub fn running(&self) -> bool {
        self.stop.is_some() && self.tasks.iter().all(|t| !t.is_finished())
    }
    pub async fn stop(&mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        for mut task in self.tasks.drain(..) {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                task.abort();
                let _ = task.await;
            }
        }
        let result = if let (Some(factory), Some(settings), Some(device)) =
            (&self.factory, &self.settings, &self.device)
        {
            factory.close(settings, device).await
        } else {
            Ok(())
        };
        self.device.take();
        *self
            .peers
            .write()
            .map_err(|_| Error::Platform("peer state poisoned".into()))? = Arc::default();
        result
    }
}

async fn relay_connection(
    endpoint: &RelayEndpoint,
    factory: &dyn TunFactory,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let _ = factory;
    use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
    let mut roots = rustls::RootCertStore::empty();
    if endpoint.ca.is_empty() {
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(cert);
        }
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        for cert in CertificateDer::pem_slice_iter(endpoint.ca.as_bytes()) {
            roots
                .add(cert.map_err(|e| Error::Transport(e.to_string()))?)
                .map_err(|e| Error::Transport(e.to_string()))?;
        }
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| Error::Transport(e.to_string()))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"ng-wg-relay-v1".to_vec()];
    let socket = if endpoint.address.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        factory.protect_socket(socket.as_raw_fd())?;
    }
    let stream = socket.connect(endpoint.address).await?;
    stream.set_nodelay(true)?;
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::IpAddress(endpoint.address.ip().into()), stream)
        .await
        .map_err(|e| Error::Transport(e.to_string()))
}
async fn relay_worker(
    peers: PeerState,
    node: SocketAddr,
    mut plans: watch::Receiver<RelayPlan>,
    mut cancel: watch::Receiver<bool>,
    factory: Arc<dyn TunFactory>,
) {
    let started = crate::clock::millis();
    loop {
        if *cancel.borrow() {
            break;
        }
        let plan = plans.borrow().clone();
        let peer = peers.read().ok().and_then(|table| {
            table
                .by_ip
                .get(&plan.gateway.parse::<Ipv4Addr>().ok()?)
                .cloned()
        });
        if plan.endpoints.is_empty()
            || plan.token.is_none()
            || peer.is_none()
            || crate::clock::millis().saturating_sub(started) < 3000
        {
            tokio::select! {_=cancel.changed()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}
            continue;
        }
        let peer = peer.expect("checked");
        let connected = peer
            .tunnel
            .lock()
            .ok()
            .is_some_and(|tunnel| tunnel.time_since_last_handshake().is_some());
        if connected
            && crate::clock::millis()
                .saturating_sub(peer.last_rx.load(std::sync::atomic::Ordering::Acquire))
                < 5000
        {
            tokio::select! {_=cancel.changed()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}
            continue;
        }
        for endpoint in &plan.endpoints {
            let result=async{let stream=tokio::time::timeout(Duration::from_secs(5),relay_connection(endpoint,factory.as_ref())).await.map_err(|_|Error::Cancelled)??;let (mut reader,mut writer)=tokio::io::split(stream);
            relay_write(&mut writer,0,&serde_json::to_vec(plan.token.as_ref().expect("checked"))?).await?;let mut frames=relay::Reader::default();
        let (kind,_)=tokio::time::timeout(Duration::from_secs(5),frames.read(&mut reader)).await.map_err(|_|Error::Cancelled)??;if kind!=2{return Err(Error::Unauthorized);}
            let bridge=UdpSocket::bind("127.0.0.1:0").await?;let local=bridge.local_addr()?;if let Ok(mut address)=peer.endpoint.lock(){*address=local;}
            let mut bytes=vec![0;MAX_DATAGRAM_BYTES];loop{tokio::select!{
                _=cancel.changed()=>break,
                _=plans.changed()=>{let current=plans.borrow().clone();if let Some(token)=current.token{relay_write(&mut writer,0,&serde_json::to_vec(&token)?).await?;}},
                packet=frames.read(&mut reader)=>{let (kind,packet)=packet?;if kind==1{bridge.send_to(packet,node).await?;}},
                packet=bridge.recv_from(&mut bytes)=>{let (length,_)=packet?;relay_write(&mut writer,1,&bytes[..length]).await?;}
            }}Ok::<_,Error>(())}.await;
            if let Some(address) = peer.peer.endpoints.first().and_then(|v| v.parse().ok()) {
                if let Ok(mut current) = peer.endpoint.lock() {
                    *current = address;
                }
            }
            if result.is_ok() || *cancel.borrow() {
                break;
            }
        }
        tokio::select! {_=cancel.changed()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
        for task in self.tasks.drain(..) {
            task.abort();
        }
        zeroize::Zeroize::zeroize(&mut self.secret);
    }
}
fn exclude_routes(routes: Vec<String>, addresses: &[Ipv4Addr]) -> Result<Vec<String>> {
    fn subtract(net: ipnet::Ipv4Net, address: Ipv4Addr, output: &mut Vec<ipnet::Ipv4Net>) {
        if !net.contains(&address) {
            output.push(net);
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
        subtract(first, address, output);
        subtract(second, address, output);
    }
    let mut nets: Vec<ipnet::Ipv4Net> = routes
        .iter()
        .map(|route| route.parse().map_err(|_| Error::Invalid("invalid_route")))
        .collect::<Result<_>>()?;
    for address in addresses {
        let mut output = Vec::new();
        for net in nets {
            subtract(net, *address, &mut output);
        }
        nets = output;
    }
    let mut output: Vec<_> = nets.into_iter().map(|net| net.to_string()).collect();
    output.sort();
    output.dedup();
    Ok(output)
}
fn stun_reply(packet: &[u8], address: SocketAddr) -> Option<Vec<u8>> {
    if packet.len() != 20 || packet[..2] != [0, 1] || packet[4..8] != [0x21, 0x12, 0xa4, 0x42] {
        return None;
    }
    let ip: Vec<u8> = match address.ip() {
        IpAddr::V4(ip) => ip.octets().to_vec(),
        IpAddr::V6(ip) => ip.octets().to_vec(),
    };
    let length = ip.len() + 8;
    let mut reply = vec![1, 1, 0, length as u8, 0x21, 0x12, 0xa4, 0x42];
    reply.extend_from_slice(&packet[8..20]);
    reply.extend_from_slice(&[
        0,
        0x20,
        0,
        (ip.len() + 4) as u8,
        0,
        if ip.len() == 4 { 1 } else { 2 },
    ]);
    reply.extend_from_slice(&(address.port() ^ 0x2112).to_be_bytes());
    let mut mask = vec![0x21, 0x12, 0xa4, 0x42];
    mask.extend_from_slice(&packet[8..20]);
    for (i, byte) in ip.iter().enumerate() {
        reply.push(byte ^ mask[i]);
    }
    Some(reply)
}
fn stun_mapped(packet: &[u8]) -> Option<([u8; 12], SocketAddr)> {
    if packet.len() < 32
        || packet[..2] != [1, 1]
        || packet[4..8] != [0x21, 0x12, 0xa4, 0x42]
        || packet[20..22] != [0, 0x20]
    {
        return None;
    }
    let id = packet[8..20].try_into().ok()?;
    let port = u16::from_be_bytes(packet[26..28].try_into().ok()?) ^ 0x2112;
    let mut mask = vec![0x21, 0x12, 0xa4, 0x42];
    mask.extend_from_slice(&packet[8..20]);
    let ip = match packet[25] {
        1 => IpAddr::V4(Ipv4Addr::new(
            packet[28] ^ mask[0],
            packet[29] ^ mask[1],
            packet[30] ^ mask[2],
            packet[31] ^ mask[3],
        )),
        2 if packet.len() >= 44 => {
            let mut octets = [0; 16];
            for i in 0..16 {
                octets[i] = packet[28 + i] ^ mask[i];
            }
            IpAddr::V6(octets.into())
        }
        _ => return None,
    };
    Some((id, SocketAddr::new(ip, port)))
}
