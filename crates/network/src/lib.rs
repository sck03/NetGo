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
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::{net::UdpSocket, sync::watch, task::JoinHandle};
#[cfg(any(target_os = "ios", test))]
mod packet_flow;
#[cfg(target_os = "ios")]
pub use packet_flow::PacketDevice as AsyncDevice;
#[cfg(not(target_os = "ios"))]
pub use tun_rs::AsyncDevice;

mod fragments;
mod health;
mod peers;
mod policy;
mod relay_worker;
mod routing;
mod workers;

use health::Endpoint;
pub use health::{NetworkStats, PeerHealth};
use policy::Filter;
pub use routing::{NativeTun, TunFactory, TunSettings};

type Probes = Arc<Mutex<BTreeMap<[u8; 12], tokio::sync::oneshot::Sender<SocketAddr>>>>;

struct PeerTunnel {
    index: u32,
    ip: Ipv4Addr,
    peer: TunnelPeer,
    tunnel: Mutex<Tunn>,
    endpoint: Mutex<Endpoint>,
    started: std::sync::atomic::AtomicBool,
    last_rx: std::sync::atomic::AtomicU64,
    candidates: Vec<SocketAddr>,
    last_probe: std::sync::atomic::AtomicU64,
}
#[derive(Clone, Default, PartialEq, Eq)]
struct RelayPlan {
    endpoints: Vec<RelayEndpoint>,
    token: Option<RelayToken>,
    gateway: String,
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
    probes: Probes,
    previous: Option<String>,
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
    // All data-plane sockets are dual-stack IPv6 sockets created by socket().
    // Map IPv4 once here without querying the socket on every packet.
    let address = match address {
        SocketAddr::V4(v) => SocketAddr::new(v.ip().to_ipv6_mapped().into(), v.port()),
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
            previous: None,
            probes: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }
    pub fn public_key(&self) -> String {
        public_key(self.secret)
    }
    pub async fn endpoints(&self, server: SocketAddr) -> Result<Vec<String>> {
        if server.port() == 0 || server.ip().is_unspecified() || server.ip().is_multicast() {
            return Err(Error::Invalid("invalid_candidate"));
        }
        let route = std::net::UdpSocket::bind(if server.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })?;
        route.connect(server)?;
        let mut endpoints = vec![
            SocketAddr::new(route.local_addr()?.ip(), self.socket.local_addr()?.port()).to_string(),
        ];
        let transaction = netgo_domain::crypto::random_bytes::<12>();
        let mut request = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
        request.extend_from_slice(&transaction);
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
                && unmap(address) == server
                && let Some((id, mapped)) = stun_mapped(&bytes[..length])
                && id == transaction
            {
                endpoints.push(mapped.to_string());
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
    pub fn routes_changed(
        &self,
        plan: &NetworkPlan,
        control_ip: IpAddr,
        internet: bool,
    ) -> Result<bool> {
        if plan.topology.is_none() {
            return Ok(false);
        }
        let desired = TunSettings::client(plan, control_ip, internet)?;
        Ok(self.settings.as_ref() != Some(&desired))
    }

    pub async fn start(
        &mut self,
        plan: &NetworkPlan,
        control_ip: IpAddr,
        internet: bool,
        factory: Arc<dyn TunFactory>,
    ) -> Result<()> {
        // A failed close retains the device and its remaining owned changes.
        // Finish that cleanup before replacing it with a new configuration.
        if self.device.is_some() {
            self.stop().await?;
        }
        let settings = TunSettings::client(plan, control_ip, internet)?;
        self.protect(factory.as_ref())?;
        let device = factory.open(&settings).await?;
        self.factory = Some(factory.clone());
        self.device = Some(device.clone());
        let configured = factory
            .configure(self.settings.insert(settings), &device)
            .await;
        if let Err(error) = configured.and_then(|_| self.update(plan)) {
            return match self.stop().await {
                Ok(()) => Err(error),
                Err(cleanup) => Err(Error::Platform(format!(
                    "{error:?}; network rollback: {cleanup:?}"
                ))),
            };
        }
        self.launch(device);
        Ok(())
    }
    pub fn update(&mut self, plan: &NetworkPlan) -> Result<()> {
        let lease = &plan.lease;
        let ttl = lease
            .expires_at
            .timestamp_millis()
            .saturating_sub(plan.server_unix_ms);
        if ttl <= 0 {
            return Err(Error::Unavailable("session_ended"));
        }
        let deadline = clock::millis().saturating_add(ttl as u64);
        if let Some(topology) = &plan.topology {
            let local = lease
                .ip
                .parse()
                .map_err(|_| Error::Invalid("invalid_tunnel_address"))?;
            let gateway = topology
                .gateway
                .parse()
                .map_err(|_| Error::Invalid("invalid_gateway"))?;
            let filter = Filter::client(
                local,
                gateway,
                &lease.resources,
                &topology.remote_routes,
                deadline,
            )?;
            self.sync_peers(&topology.peers, &lease.ip)?;
            *self
                .filter
                .write()
                .map_err(|_| Error::Platform("network filter poisoned".into()))? = Some(filter);
            self.previous = Some(plan.topology_id.clone());
            self.relay.send_replace(RelayPlan {
                endpoints: topology.relays.clone(),
                token: plan.relay_ticket.clone(),
                gateway: topology.gateway.clone(),
            });
        } else {
            if self.previous.as_ref() != Some(&plan.topology_id) {
                return Err(Error::Protocol);
            }
            let mut filter = self
                .filter
                .write()
                .map_err(|_| Error::Platform("network filter poisoned".into()))?;
            filter.as_mut().ok_or(Error::Protocol)?.deadline = deadline;
            drop(filter);
            if let Some(ticket) = &plan.relay_ticket {
                self.relay
                    .send_modify(|relay| relay.token = Some(ticket.clone()));
            }
        }
        Ok(())
    }
    pub async fn gateway(secret: [u8; 32], config: &ServerConfig) -> Result<Self> {
        let mut node = Self::prepare(secret).await?;
        node.socket = Arc::new(socket(config.gateway_port())?);
        let settings = TunSettings {
            address: config.site.gateway_ip.clone(),
            prefix: config.overlay_cidr.prefix_len(),
            routes: vec![],
            dns: vec![],
            name: config.interface.clone(),
        };
        let factory: Arc<dyn TunFactory> = Arc::new(NativeTun);
        // The gateway helper owns route/DNS setup; this empty plan only opens
        // the device and therefore needs no additional factory configuration.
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

        let filter = Filter::gateway(address, policy)?;
        self.sync_peers(&policy.peers, gateway)?;
        *self
            .filter
            .write()
            .map_err(|_| Error::Platform("network filter poisoned".into()))? = Some(filter);
        Ok(())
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
            (&self.factory, &mut self.settings, &self.device)
        {
            factory.close(settings, device).await
        } else {
            Ok(())
        };
        if result.is_ok() {
            self.device.take();
            self.settings.take();
            self.factory.take();
        }
        self.previous = None;
        self.relay.send_replace(RelayPlan::default());
        *self
            .peers
            .write()
            .map_err(|_| Error::Platform("peer state poisoned".into()))? = Arc::default();
        result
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
/// Encode the binding reply used by both the gateway and relay listeners.
pub fn stun_reply(packet: &[u8], address: SocketAddr) -> Option<Vec<u8>> {
    if packet.len() != 20 || packet[..2] != [0, 1] || packet[4..8] != [0x21, 0x12, 0xa4, 0x42] {
        return None;
    }
    let ip = address.ip().to_canonical();
    let octets: &[u8] = match ip {
        IpAddr::V4(ip) => &ip.octets(),
        IpAddr::V6(ip) => &ip.octets(),
    };
    let length = octets.len() + 8;
    let mut reply = Vec::with_capacity(20 + length);
    reply.extend_from_slice(&[1, 1, 0, length as u8]);
    reply.extend_from_slice(&packet[4..20]);
    reply.extend_from_slice(&[
        0,
        0x20,
        0,
        (octets.len() + 4) as u8,
        0,
        if ip.is_ipv4() { 1 } else { 2 },
    ]);
    reply.extend_from_slice(&(address.port() ^ 0x2112).to_be_bytes());
    reply.extend(
        octets
            .iter()
            .zip(&packet[4..20])
            .map(|(byte, mask)| byte ^ mask),
    );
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
    let mask = &packet[4..20];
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
