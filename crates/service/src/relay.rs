//! TLS WireGuard forwarding and shared-443 routing. Inner packets remain WireGuard encrypted.
use netgo_domain::{Error, RelayToken, Result, crypto, now};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_rustls::TlsAcceptor;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayConfig {
    pub listen: SocketAddr,
    pub stun: SocketAddr,
    pub control: SocketAddr,
    pub wireguard: SocketAddr,
    pub certificate: PathBuf,
    pub key: PathBuf,
    pub site_id: String,
    pub site_key: String,
}
use netgo_network::relay::{Reader, write};
fn authenticate(config: &RelayConfig, bytes: &[u8]) -> Result<i64> {
    let token: RelayToken = serde_json::from_slice(bytes)?;
    if token.claims.site_id != config.site_id
        || token.claims.expires_ms <= now().timestamp_millis()
        || token.claims.expires_ms - token.claims.issued_ms > 30000
        || token.claims.issued_ms > now().timestamp_millis() + 30000
    {
        return Err(Error::Unauthorized);
    }
    crypto::verify(
        &config.site_key,
        &serde_json::to_vec(&token.claims)?,
        &token.signature,
    )?;
    Ok(token.claims.expires_ms)
}
async fn forward(stream: TcpStream, acceptor: TlsAcceptor, config: Arc<RelayConfig>) -> Result<()> {
    let stream = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(stream))
        .await
        .map_err(|_| Error::Cancelled)?
        .map_err(|e| Error::Transport(e.to_string()))?;
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut frames = Reader::default();
    let (kind, bytes) = tokio::time::timeout(Duration::from_secs(5), frames.read(&mut reader))
        .await
        .map_err(|_| Error::Cancelled)??;
    if kind != 0 {
        return Err(Error::Unauthorized);
    }
    let mut expires = authenticate(&config, bytes)?;
    write(&mut writer, 2, b"ok").await?;
    let socket = UdpSocket::bind(if config.wireguard.is_ipv4() {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    })
    .await?;
    socket.connect(config.wireguard).await?;
    let mut packet = vec![0; netgo_network::MAX_DATAGRAM_BYTES];
    loop {
        let remaining = expires.saturating_sub(now().timestamp_millis());
        if remaining <= 0 {
            return Err(Error::Unauthorized);
        }
        tokio::select! {
            frame = frames.read(&mut reader) => {
                let (kind, bytes) = frame?;
                match kind {
                    0 => {
                        expires = authenticate(&config, bytes)?;
                        write(&mut writer, 2, b"ok").await?;
                    }
                    1 if bytes.len() >= 4 => { socket.send(bytes).await?; }
                    2 => write(&mut writer, 2, b"pong").await?,
                    _ => return Err(Error::Invalid("invalid_relay_frame")),
                }
            },
            received = socket.recv(&mut packet) => {
                write(&mut writer, 1, &packet[..received?]).await?;
            },
            _ = tokio::time::sleep(Duration::from_millis(remaining as u64)) => return Err(Error::Unauthorized),
        }
    }
}
fn is_relay(hello: &[u8]) -> Option<bool> {
    if hello.len() < 5 {
        return None;
    }
    if hello[0] != 22 {
        return Some(false);
    }
    let size = u16::from_be_bytes([hello[3], hello[4]]) as usize;
    if size > 65530 {
        return Some(false);
    }
    if hello.len() < size + 5 {
        return None;
    }
    let data = &hello[5..size + 5];
    if data.len() < 39 || data[0] != 1 {
        return Some(false);
    }
    let mut index = 38;
    let session = *data.get(index)? as usize;
    index += 1 + session;
    let cipher = u16::from_be_bytes([*data.get(index)?, *data.get(index + 1)?]) as usize;
    index += 2 + cipher;
    let compression = *data.get(index)? as usize;
    index += 1 + compression;
    let extensions = u16::from_be_bytes([*data.get(index)?, *data.get(index + 1)?]) as usize;
    index += 2;
    let end = (index + extensions).min(data.len());
    while index + 4 <= end {
        let kind = u16::from_be_bytes([data[index], data[index + 1]]);
        let length = u16::from_be_bytes([data[index + 2], data[index + 3]]) as usize;
        index += 4;
        if index + length > end {
            return Some(false);
        }
        if kind == 16 {
            let value = &data[index..index + length];
            return Some(
                value
                    .windows(b"ng-wg-relay-v1".len())
                    .any(|value| value == b"ng-wg-relay-v1"),
            );
        }
        index += length;
    }
    Some(false)
}
pub async fn run(config: RelayConfig) -> Result<()> {
    crypto::fixed::<32>(&config.site_key)?;
    if !config.control.ip().is_loopback() || !config.wireguard.ip().is_loopback() {
        return Err(Error::Invalid("local_forwarding_required"));
    }
    let certificate = CertificateDer::pem_file_iter(&config.certificate)
        .map_err(|e| Error::Platform(e.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| Error::Platform(e.to_string()))?;
    let key =
        PrivateKeyDer::from_pem_file(&config.key).map_err(|e| Error::Platform(e.to_string()))?;
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| Error::Transport(e.to_string()))?
    .with_no_client_auth()
    .with_single_cert(certificate, key)
    .map_err(|e| Error::Transport(e.to_string()))?;
    tls.alpn_protocols = vec![b"ng-wg-relay-v1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let config = Arc::new(config);
    let listener = TcpListener::bind(config.listen).await?;
    let stun = UdpSocket::bind(config.stun).await?;
    let mut connections = tokio::task::JoinSet::new();
    let shutdown = tokio::signal::ctrl_c();
    let binding = serve_stun(stun);
    tokio::pin!(shutdown, binding);
    loop {
        tokio::select! {
            result = &mut shutdown => break result?,
            result = &mut binding => return result,
            _ = connections.join_next(), if !connections.is_empty() => {}
            incoming = listener.accept() => {
                let (stream, _) = incoming?;
                if connections.len() < 256 {
                    connections.spawn(route_connection(stream, acceptor.clone(), config.clone()));
                }
            }
        }
    }
    connections.shutdown().await;
    Ok(())
}

async fn serve_stun(stun: UdpSocket) -> Result<()> {
    let mut bytes = [0; 256];
    loop {
        let (length, address) = stun.recv_from(&mut bytes).await?;
        if let Some(reply) = netgo_network::stun_reply(&bytes[..length], address) {
            let _ = stun.send_to(&reply, address).await;
        }
    }
}

async fn route_connection(
    mut stream: TcpStream,
    acceptor: TlsAcceptor,
    config: Arc<RelayConfig>,
) -> Result<()> {
    let relay = tokio::time::timeout(Duration::from_secs(5), classify(&stream))
        .await
        .map_err(|_| Error::Cancelled)??;
    if relay {
        return forward(stream, acceptor, config).await;
    }
    let mut target = TcpStream::connect(config.control).await?;
    tokio::io::copy_bidirectional(&mut stream, &mut target).await?;
    Ok(())
}

// Peek only the first TLS record. Release its scratch space before forwarding.
async fn classify(stream: &TcpStream) -> Result<bool> {
    let mut bytes = vec![0; 4096];
    loop {
        let length = stream.peek(&mut bytes).await?;
        if length == 0 {
            return Err(Error::Cancelled);
        }
        if let Some(route) = is_relay(&bytes[..length]) {
            return Ok(route);
        }
        if length >= 5 {
            let required = 5 + usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
            if required > bytes.len() {
                bytes.resize(required, 0);
                continue;
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
