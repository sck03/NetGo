use super::*;
impl Network {
    pub(super) fn sync_peers(&self, peers: &[TunnelPeer], local: &str) -> Result<()> {
        let previous = self
            .peers
            .read()
            .map_err(|_| Error::Platform("peer state poisoned".into()))?
            .clone();
        let unchanged = |peer: &TunnelPeer| {
            previous.by_id.get(&peer.id).filter(|old| {
                old.peer.ip == peer.ip
                    && old.peer.public_key == peer.public_key
                    && old.peer.endpoints == peer.endpoints
            })
        };
        let mut remote = peers.iter().filter(|peer| peer.ip != local);
        let same_peers = remote.clone().count() == previous.by_id.len()
            && remote.all(|peer| unchanged(peer).is_some());
        if same_peers {
            return Ok(());
        }
        let mut next = PeerTable::default();
        for peer in peers {
            if peer.ip == local {
                continue;
            }
            let candidates: Vec<SocketAddr> = peer
                .endpoints
                .iter()
                .filter_map(|v| v.parse().ok())
                .collect();
            let Some(&endpoint) = candidates.first() else {
                continue;
            };
            let ip = peer
                .ip
                .parse::<Ipv4Addr>()
                .map_err(|_| Error::Invalid("invalid_peer_ip"))?;
            if next.by_ip.contains_key(&ip) || next.by_id.contains_key(&peer.id) {
                return Err(Error::Invalid("duplicate_peer"));
            }
            if let Some(existing) = unchanged(peer) {
                next.by_index.insert(existing.index, existing.clone());
                next.by_ip.insert(ip, existing.clone());
                next.by_id.insert(peer.id.clone(), existing.clone());
                continue;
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
                ip,
                peer: peer.clone(),
                tunnel: Mutex::new(tunnel),
                endpoint: Mutex::new(Endpoint::direct(endpoint)),
                started: std::sync::atomic::AtomicBool::new(false),
                last_rx: std::sync::atomic::AtomicU64::new(0),
                candidates,
                last_probe: std::sync::atomic::AtomicU64::new(0),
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
}
