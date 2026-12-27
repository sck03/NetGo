use super::*;
#[tokio::test]
async fn public_endpoint_probes_use_the_wireguard_socket_and_ipv6() {
    let server = socket(18500).unwrap();
    let worker = crate::runtime().spawn(async move {
        for _ in 0..2 {
            let mut buffer = [0; 128];
            let (length, address) = server.recv_from(&mut buffer).await.unwrap();
            let reply = stun_reply(&buffer[..length], unmap(address)).unwrap();
            send(&server, &reply, unmap(address)).await.unwrap();
        }
    });
    let network = Network::prepare([2; 32]).await.unwrap();
    let port = network.socket.local_addr().unwrap().port();
    for target in ["127.0.0.1", "::1"] {
        let endpoints = network.endpoints(target.parse().unwrap()).await.unwrap();
        assert!(endpoints.iter().any(|endpoint| {
            endpoint
                .parse::<SocketAddr>()
                .is_ok_and(|endpoint| endpoint.port() == port)
        }));
    }
    worker.await.unwrap();
}
#[test]
fn rejects_noncanonical_and_low_order_wireguard_keys() {
    assert!(wireguard_key(&STANDARD.encode([0; 32])).is_err());
    let valid = public_key([8; 32]);
    assert!(wireguard_key(&valid).is_ok());
    assert!(wireguard_key(valid.trim_end_matches('=')).is_err());
}
