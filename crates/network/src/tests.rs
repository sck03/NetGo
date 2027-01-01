use super::*;

#[test]
fn binding_reply_round_trips_both_address_families() {
    let mut request = [0u8; 20];
    request[..8].copy_from_slice(&[0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42]);
    request[8..].copy_from_slice(b"test-address");
    for address in ["192.0.2.1:4567", "[2001:db8::42]:3456"] {
        let address = address.parse().unwrap();
        let reply = stun_reply(&request, address).unwrap();
        assert_eq!(stun_mapped(&reply), Some((*b"test-address", address)));
    }
}

#[tokio::test]
async fn public_endpoint_probes_use_the_wireguard_socket_and_ipv6() {
    let server = socket(0).unwrap();
    let discovery_port = server.local_addr().unwrap().port();
    let worker = crate::runtime().spawn(async move {
        for _ in 0..2 {
            let mut buffer = [0; 128];
            let (length, address) = server.recv_from(&mut buffer).await.unwrap();
            let observed = SocketAddr::new("192.0.2.9".parse().unwrap(), address.port());
            let reply = stun_reply(&buffer[..length], observed).unwrap();
            send(&server, &reply, unmap(address)).await.unwrap();
        }
    });
    let network = Network::prepare([2; 32]).await.unwrap();
    let port = network.socket.local_addr().unwrap().port();
    for target in ["127.0.0.1", "::1"] {
        let server = SocketAddr::new(target.parse().unwrap(), discovery_port);
        let endpoints = network.endpoints(server).await.unwrap();
        assert!(endpoints.contains(&format!("192.0.2.9:{port}")));
    }
    tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap();
}
#[test]
fn rejects_noncanonical_and_low_order_wireguard_keys() {
    assert!(wireguard_key(&STANDARD.encode([0; 32])).is_err());
    let valid = public_key([8; 32]);
    assert!(wireguard_key(&valid).is_ok());
    assert!(wireguard_key(valid.trim_end_matches('=')).is_err());
}

#[tokio::test]
async fn shortcut_requires_recent_authenticated_traffic_and_falls_back() {
    let network = Network::prepare([1; 32]).await.unwrap();
    let devices = [2u8, 3].map(|id| TunnelPeer {
        id: id.to_string(),
        public_key: public_key([id; 32]),
        ip: format!("100.96.0.{id}"),
        endpoints: vec!["192.0.2.1:1111".into(), "192.0.2.2:2222".into()],
    });
    network.sync_peers(&devices, "100.96.0.1").unwrap();
    let table = network.peers.read().unwrap();
    let gw = devices[0].ip.parse().unwrap();
    let dst = devices[1].ip.parse().unwrap();
    let selected = |time| table.route(dst, gw, time).unwrap().ip;
    assert_eq!(selected(100), gw);
    let direct = table.by_ip.get(&dst).unwrap();
    assert_eq!(direct.candidates.len(), 2);
    direct
        .last_rx
        .store(101, std::sync::atomic::Ordering::Release);
    assert_eq!(selected(102), dst);
    assert_eq!(selected(7000), gw);
    assert_eq!(table.route(dst, Ipv4Addr::LOCALHOST, 7000).unwrap().ip, dst);
}
