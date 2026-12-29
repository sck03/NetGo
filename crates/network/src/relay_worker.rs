//! Relay selection and frame forwarding share the same cancellation boundary.
use super::*;
use tokio::time::{sleep, timeout};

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
    config.alpn_protocols = vec![relay::ALPN.to_vec()];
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
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::IpAddress(endpoint.address.ip().into()), stream)
        .await
        .map_err(|e| Error::Transport(e.to_string()))?;
    if stream.get_ref().1.alpn_protocol() != Some(relay::ALPN) {
        return Err(Error::Protocol);
    }
    Ok(stream)
}

async fn forward(
    peer: &PeerTunnel,
    peers: &PeerState,
    node: SocketAddr,
    endpoint: &RelayEndpoint,
    token: &RelayToken,
    factory: &dyn TunFactory,
    plans: &mut watch::Receiver<RelayPlan>,
) -> Result<()> {
    let stream = timeout(Duration::from_secs(5), relay_connection(endpoint, factory))
        .await
        .map_err(|_| Error::Cancelled)??;
    let (mut reader, mut writer) = tokio::io::split(stream);
    relay_write(&mut writer, 0, &serde_json::to_vec(token)?).await?;
    let mut frames = relay::Reader::default();
    let (kind, _) = timeout(Duration::from_secs(5), frames.read(&mut reader))
        .await
        .map_err(|_| Error::Cancelled)??;
    if kind != 2 {
        return Err(Error::Unauthorized);
    }
    if peer.recent() {
        return Ok(());
    }
    let bridge = UdpSocket::bind("127.0.0.1:0").await?;
    let local = bridge.local_addr()?;
    {
        let mut address = peer.endpoint.lock().map_err(|_| Error::Conflict)?;
        address.bridge = Some(local);
        address.target = local;
        address.path = "";
        peer.started
            .store(false, std::sync::atomic::Ordering::Release);
    }
    let mut bytes = vec![0; MAX_DATAGRAM_BYTES];
    loop {
        tokio::select! {
            change = plans.changed() => {
                if change.is_err() { return Ok(()); }
                let current = plans.borrow_and_update().clone();
                let Some(token) = current.token else {return Ok(())};
                let same_peer = peers.read().is_ok_and(|table|
                    table.by_ip.get(&peer.ip).is_some_and(|active| std::ptr::eq(active.as_ref(), peer)));
                if !same_peer || current.gateway!=peer.peer.ip || !current.endpoints.iter().any(|e| e==endpoint)
                    || peer.endpoint.lock().is_ok_and(|e| e.path=="direct") { return Ok(()); }
                relay_write(&mut writer,0,&serde_json::to_vec(&token)?).await?;
            }
            packet = frames.read(&mut reader) => {
                let (kind,packet) = packet?;
                if kind==1 {bridge.send_to(packet,node).await?;}
            }
            packet = bridge.recv_from(&mut bytes) => {
                let (length,addr) = packet?;
                if addr==node {relay_write(&mut writer,1,&bytes[..length]).await?;}
            }
        }
    }
}

pub(super) async fn run(
    peers: PeerState,
    node: SocketAddr,
    mut plans: watch::Receiver<RelayPlan>,
    mut cancel: watch::Receiver<bool>,
    factory: Arc<dyn TunFactory>,
) {
    let mut delay = Duration::from_secs(3);
    loop {
        tokio::select! {
            _=cancel.changed()=>break,
            _=sleep(delay)=>{}
        }
        delay = Duration::from_secs(2);
        let plan = plans.borrow_and_update().clone();
        let Some(token) = plan.token else { continue };
        let peer = peers.read().ok().and_then(|table| {
            table
                .by_ip
                .get(&plan.gateway.parse::<Ipv4Addr>().ok()?)
                .cloned()
        });
        let Some(peer) = peer else { continue };
        if peer.recent() {
            continue;
        }
        for endpoint in &plan.endpoints {
            let result = tokio::select! {
                _=cancel.changed()=>return,
                result=forward(&peer,&peers,node,endpoint,&token,factory.as_ref(),&mut plans)=>result,
            };
            if let Ok(mut current) = peer.endpoint.lock()
                && let Some(bridge) = current.bridge.take()
                && current.target == bridge
                && let Some(direct) = peer.peer.endpoints.iter().find_map(|v| v.parse().ok())
            {
                *current = Endpoint::direct(direct);
                peer.last_rx.store(0, std::sync::atomic::Ordering::Release);
                peer.started
                    .store(false, std::sync::atomic::Ordering::Release);
            }
            if result.is_ok() {
                break;
            }
        }
    }
}
