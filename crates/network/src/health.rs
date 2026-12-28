//! Reachability is established by WireGuard, never by TUN creation or a socket address.
use super::*;
use std::sync::atomic::Ordering;

const RECENT_MS: u64 = 90_000;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct PeerHealth {
    pub id: String,
    pub ip: String,
    pub gateway: bool,
    pub path: String,
    pub last_rx_ms: Option<u64>,
    pub handshake_age_ms: Option<u64>,
    pub latency_ms: Option<u32>,
    pub reachable: bool,
}

#[derive(Default)]
pub struct NetworkStats {
    pub rx: u64,
    pub tx: u64,
    pub peers: Vec<PeerHealth>,
}

pub(super) struct Endpoint {
    pub target: SocketAddr,
    pub bridge: Option<SocketAddr>,
    pub path: &'static str,
}
impl Endpoint {
    pub(super) fn direct(target: SocketAddr) -> Self {
        Self {
            target,
            bridge: None,
            path: "",
        }
    }
    pub(super) fn observe(&mut self, address: SocketAddr) {
        self.target = address;
        self.path = if self.bridge == Some(address) {
            "relay"
        } else {
            "direct"
        };
    }
}

impl PeerTunnel {
    pub(super) fn recent(&self) -> bool {
        let last = self.last_rx.load(Ordering::Acquire);
        last != 0
            && clock::millis().saturating_sub(last) <= RECENT_MS
            && self
                .tunnel
                .lock()
                .ok()
                .is_some_and(|t| t.time_since_last_handshake().is_some())
    }
    fn health(&self, gateway: bool) -> PeerHealth {
        let last = self.last_rx.load(Ordering::Acquire);
        let last_rx_ms = (last != 0).then(|| clock::millis().saturating_sub(last));
        let (age, latency_ms) = self
            .tunnel
            .lock()
            .ok()
            .map(|t| {
                let (age, _, _, _, rtt) = t.stats();
                (age.map(|v| v.as_millis() as u64), rtt)
            })
            .unwrap_or_default();
        let path = self.endpoint.lock().map(|v| v.path).unwrap_or_default();
        let reachable =
            age.is_some() && !path.is_empty() && last_rx_ms.is_some_and(|v| v <= RECENT_MS);
        PeerHealth {
            id: self.peer.id.clone(),
            ip: self.peer.ip.clone(),
            gateway,
            path: if reachable {
                path.into()
            } else {
                String::new()
            },
            last_rx_ms,
            handshake_age_ms: age,
            latency_ms,
            reachable,
        }
    }
}

impl Network {
    pub fn traffic_totals(&self) -> (u64, u64) {
        (
            self.counters.rx.load(Ordering::Relaxed),
            self.counters.tx.load(Ordering::Relaxed),
        )
    }
    pub fn stats(&self) -> NetworkStats {
        let gateway = self
            .filter
            .read()
            .ok()
            .and_then(|f| f.as_ref().map(|f| f.gateway));
        let table = self
            .peers
            .read()
            .map(|table| table.clone())
            .unwrap_or_default();
        let (rx, tx) = self.traffic_totals();
        NetworkStats {
            rx,
            tx,
            peers: table
                .by_ip
                .iter()
                .map(|(ip, peer)| peer.health(Some(*ip) == gateway))
                .collect(),
        }
    }

    pub fn invalidate_paths(&mut self) -> Result<()> {
        let mut table = self
            .peers
            .write()
            .map_err(|_| Error::Platform("peer state poisoned".into()))?;
        *table = Arc::default();
        self.relay.send_replace(RelayPlan::default());
        self.previous = None;
        Ok(())
    }
}

#[test]
fn loopback_is_not_a_relay_until_confirmed_by_the_bridge() {
    let addr = SocketAddr::from(([127, 0, 0, 1], 1234));
    let mut ep = Endpoint::direct(addr);
    assert_eq!(ep.path, "");
    ep.observe(addr);
    assert_eq!(ep.path, "direct");
    ep.bridge = Some(addr);
    ep.observe(addr);
    assert_eq!(ep.path, "relay");
}
