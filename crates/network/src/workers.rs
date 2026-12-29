//! Cancellable data-plane loops. Unexpected task exit is observed by the owner.
use super::*;
use std::{io::ErrorKind, sync::atomic::Ordering};

#[derive(Clone)]
struct Plane {
    socket: Arc<UdpSocket>,
    device: Arc<AsyncDevice>,
    peers: PeerState,
    filter: Arc<RwLock<Option<Filter>>>,
    counters: Arc<Counters>,
}

fn retryable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
    )
}

impl Network {
    pub(super) fn launch(&mut self, device: Arc<AsyncDevice>) {
        let (stop, stopped) = watch::channel(false);
        self.stop = Some(stop);
        let plane = Plane {
            socket: self.socket.clone(),
            device,
            peers: self.peers.clone(),
            filter: self.filter.clone(),
            counters: self.counters.clone(),
        };
        self.tasks
            .push(runtime().spawn(plane.clone().inbound(self.probes.clone(), stopped.clone())));
        self.tasks
            .push(runtime().spawn(plane.clone().outbound(stopped.clone())));
        self.tasks
            .push(runtime().spawn(plane.timers(stopped.clone())));
        if self.previous.is_some()
            && let Some(factory) = self.factory.clone()
        {
            let port = self.socket.local_addr().map(|v| v.port()).unwrap_or(0);
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            self.tasks.push(runtime().spawn(relay_worker::run(
                self.peers.clone(),
                address,
                self.relay.subscribe(),
                stopped,
                factory,
            )));
        }
    }
}

enum Received<'a> {
    Reply(&'a [u8]),
    Packet(&'a [u8]),
    KeepAlive,
}

impl PeerTunnel {
    fn receive<'a>(
        &self,
        address: SocketAddr,
        input: &[u8],
        output: &'a mut [u8],
    ) -> Option<Received<'a>> {
        let mut tunnel = self.tunnel.lock().ok()?;
        let result = match tunnel.decapsulate(Some(address.ip()), input, output) {
            TunnResult::WriteToNetwork(bytes) => Received::Reply(bytes),
            TunnResult::WriteToTunnelV4(bytes, _) => Received::Packet(bytes),
            TunnResult::Done if !input.is_empty() => Received::KeepAlive,
            _ => return None,
        };
        if tunnel.time_since_last_handshake().is_some() {
            self.endpoint.lock().ok()?.observe(address);
            self.last_rx.store(clock::millis(), Ordering::Release);
        }
        Some(result)
    }
    async fn transmit(&self, socket: &UdpSocket, bytes: &[u8]) -> bool {
        let target = self.endpoint.lock().ok().map(|v| v.target);
        if let Some(addr) = target {
            send(socket, bytes, addr).await.is_ok()
        } else {
            false
        }
    }
    async fn flush(&self, socket: &UdpSocket, addr: SocketAddr, output: &mut [u8]) {
        loop {
            let bytes = {
                let Ok(mut tunnel) = self.tunnel.lock() else {
                    break;
                };
                let TunnResult::WriteToNetwork(bytes) = tunnel.decapsulate(None, &[], output)
                else {
                    break;
                };
                bytes
            };
            let _ = send(socket, bytes, addr).await;
        }
    }
}

impl Plane {
    async fn inbound(self, probes: Probes, mut cancel: watch::Receiver<bool>) {
        let mut input = vec![0; MAX_DATAGRAM_BYTES];
        let mut output = vec![0; MAX_DATAGRAM_BYTES];
        let mut fragments = crate::fragments::Fragments::default();
        loop {
            let received = tokio::select! {
                _ = cancel.changed() => break,
                result = self.socket.recv_from(&mut input) => result,
            };
            let (len, address) = match received {
                Ok(v) => v,
                Err(e)
                    if retryable(&e)
                        || matches!(
                            e.kind(),
                            ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                        ) =>
                {
                    continue;
                }
                Err(_) => break,
            };
            let address = unmap(address);
            let packet = &input[..len];
            if let Some((id, mapped)) = stun_mapped(packet) {
                if let Ok(mut probes) = probes.lock()
                    && let Some(tx) = probes.remove(&id)
                {
                    let _ = tx.send(mapped);
                }
                continue;
            }
            if let Some(reply) = stun_reply(packet, address) {
                let _ = send(&self.socket, &reply, address).await;
                continue;
            }
            let Ok(table) = self.peers.read().map(|v| v.clone()) else {
                break;
            };
            // Eight low receiver-index bits belong to BoringTun. Data packets
            // have one possible recipient. Always let the tunnel validate it.
            let data = len >= 8 && packet[..4] == [4, 0, 0, 0];
            let target = if data {
                let index = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
                table.by_index.get(&(index >> 8))
            } else {
                None
            };
            for peer in target.into_iter().chain(table.by_id.values().take(if data {
                0
            } else {
                table.by_id.len()
            })) {
                let Some(received) = peer.receive(address, packet, &mut output) else {
                    continue;
                };
                match received {
                    Received::Reply(bytes) => {
                        let _ = send(&self.socket, bytes, address).await;
                    }
                    Received::Packet(bytes) => {
                        if let Some(bytes) = fragments.packet(peer.index, bytes, clock::millis()) {
                            let valid = self.filter.read().is_ok_and(|f| {
                                f.as_ref().is_some_and(|f| f.allows(peer.ip, &bytes))
                            });
                            if valid {
                                match self.device.send(&bytes).await {
                                    Ok(n) => {
                                        self.counters.rx.fetch_add(n as u64, Ordering::Relaxed);
                                    }
                                    Err(error) if retryable(&error) => {}
                                    Err(_) => return,
                                }
                            }
                        }
                    }
                    Received::KeepAlive => {}
                }
                if !data {
                    peer.flush(&self.socket, address, &mut output).await;
                }
                break;
            }
        }
    }

    async fn outbound(self, mut cancel: watch::Receiver<bool>) {
        let mut packet = vec![0; MAX_DATAGRAM_BYTES];
        let mut output = vec![0; MAX_DATAGRAM_BYTES];
        loop {
            let received = tokio::select! {
                _ = cancel.changed() => break,
                result = self.device.recv(&mut packet) => result,
            };
            let length = match received {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if retryable(&error) => continue,
                Err(_) => break,
            };
            if length < 20 || length + 32 > output.len() || packet[0] >> 4 != 4 {
                continue;
            }
            let dst = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
            let Some(gateway) = self.filter.read().ok().and_then(|v| {
                v.as_ref()
                    .filter(|f| clock::millis() < f.deadline)
                    .map(|f| f.gateway)
            }) else {
                continue;
            };
            let peer = self
                .peers
                .read()
                .ok()
                .and_then(|table| table.route(dst, gateway, clock::millis()).cloned());
            let Some(peer) = peer else { continue };
            let bytes = {
                let Ok(mut tunnel) = peer.tunnel.lock() else {
                    return;
                };
                let TunnResult::WriteToNetwork(bytes) =
                    tunnel.encapsulate(&packet[..length], &mut output)
                else {
                    continue;
                };
                bytes
            };
            if peer.transmit(&self.socket, bytes).await {
                self.counters.tx.fetch_add(length as u64, Ordering::Relaxed);
            }
        }
    }

    async fn timers(self, mut cancel: watch::Receiver<bool>) {
        let mut ticker = tokio::time::interval(Duration::from_millis(250));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut output = vec![0; 512];
        loop {
            tokio::select! {_=cancel.changed()=>break, _=ticker.tick()=>{}}
            let Ok(table) = self.peers.read().map(|table| table.clone()) else {
                break;
            };
            for peer in table.by_id.values() {
                let bytes = {
                    let Ok(mut tunnel) = peer.tunnel.lock() else {
                        return;
                    };
                    let now = clock::millis();
                    let first = !peer.started.swap(true, Ordering::Relaxed);
                    let due = now.saturating_sub(peer.last_probe.load(Ordering::Relaxed))
                        >= health::PROBE_MS;
                    let result = if first || (due && tunnel.time_since_last_handshake().is_some()) {
                        peer.last_probe.store(now, Ordering::Relaxed);
                        tunnel.encapsulate(&[], &mut output)
                    } else {
                        tunnel.update_timers(&mut output)
                    };
                    let TunnResult::WriteToNetwork(bytes) = result else {
                        continue;
                    };
                    bytes
                };
                // Only timer-generated handshakes and keepalives can fan out.
                // A normal TUN packet always uses exactly one selected path.
                let destination = peer
                    .endpoint
                    .lock()
                    .ok()
                    .map(|e| (e.target, e.bridge == Some(e.target)));
                if let Some((target, bridged)) = destination {
                    let _ = send(&self.socket, bytes, target).await;
                    if bridged || !peer.recent() {
                        for &candidate in &peer.candidates {
                            if candidate != target {
                                let _ = send(&self.socket, bytes, candidate).await;
                            }
                        }
                    }
                }
            }
        }
    }
}
