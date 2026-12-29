//! TLS WireGuard forwarding and shared-443 routing. Inner packets remain WireGuard encrypted.
use crate::certificates::TlsIdentity;
use netgo_domain::{Error, RelayToken, Result, crypto, now};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_rustls::{LazyConfigAcceptor, StartHandshake, TlsAcceptor, server::TlsStream};
use tokio_util::io::InspectReader;
mod site;
mod uplink;
use netgo_network::relay::{ALPN, Reader, write};
pub use site::SiteLink;
pub(crate) use site::{IDENTITY, SiteIdentity};
use uplink::{CONTROL, Link, WIREGUARD};

fn transport(error: impl std::fmt::Display) -> Error {
    Error::Transport(error.to_string())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayConfig {
    pub listen: SocketAddr,
    pub stun: SocketAddr,
    pub client_certificate: String,
    pub certificate: PathBuf,
    pub key: PathBuf,
    pub site_id: String,
    pub site_key: String,
}
fn authenticate(config: &RelayConfig, bytes: &[u8]) -> Result<netgo_domain::RelayClaims> {
    let token: RelayToken = serde_json::from_slice(bytes)?;
    let now = now().timestamp_millis();
    if token.claims.site_id != config.site_id
        || token.claims.expires_ms <= now
        || !(1..=30_000).contains(
            &token
                .claims
                .expires_ms
                .saturating_sub(token.claims.issued_ms),
        )
        || token.claims.issued_ms > now + 30000
    {
        return Err(Error::Unauthorized);
    }
    crypto::verify(
        &config.site_key,
        &serde_json::to_vec(&token.claims)?,
        &token.signature,
    )?;
    Ok(token.claims)
}
async fn forward(stream: TlsStream<TcpStream>, config: Arc<RelayConfig>, link: Link) -> Result<()> {
    if stream.get_ref().1.alpn_protocol() != Some(ALPN) {
        return Err(Error::Protocol);
    }
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut frames = Reader::default();
    let (kind, bytes) = tokio::time::timeout(Duration::from_secs(5), frames.read(&mut reader))
        .await
        .map_err(|_| Error::Cancelled)??;
    if kind != 0 {
        return Err(Error::Unauthorized);
    }
    let mut grant = authenticate(&config, bytes)?;
    let (mut site_read, mut site_write) = tokio::io::split(link.open(WIREGUARD).await?);
    let mut replies = Reader::default();
    write(&mut writer, 2, b"ok").await?;
    loop {
        let remaining = grant.expires_ms.saturating_sub(now().timestamp_millis());
        if remaining <= 0 {
            return Err(Error::Unauthorized);
        }
        tokio::time::timeout(Duration::from_millis(remaining as u64), async {
            tokio::select! {
                frame = frames.read(&mut reader) => {
                    let (kind, bytes) = frame?;
                    match kind {
                        0 => {
                            let next=authenticate(&config, bytes)?;
                            if next.device_id!=grant.device_id{return Err(Error::Unauthorized);}
                            grant=next;
                            write(&mut writer, 2, b"ok").await?;
                        }
                        1 if bytes.len() >= 4 => write(&mut site_write,1,bytes).await?,
                        2 => write(&mut writer, 2, b"pong").await?,
                        _ => return Err(Error::Invalid("invalid_relay_frame")),
                    }
                },
                packet = replies.read(&mut site_read) => {
                    let (kind,bytes)=packet?;
                    if kind!=1 {return Err(Error::Protocol);}
                    write(&mut writer, 1, bytes).await?;
                },
            }
            Ok::<_, Error>(())
        })
        .await
        .map_err(|_| Error::Unauthorized)??;
    }
}
impl RelayConfig {
    pub(crate) fn acceptors(&self) -> Result<(TlsAcceptor, TlsAcceptor)> {
        crypto::fixed::<32>(&self.site_key)?;
        let identity = TlsIdentity::load(&self.certificate, &self.key)?;
        let private = uplink::acceptor(self, identity.chain.clone(), identity.key.clone_key())?;
        let mut public = identity.server()?;
        public.alpn_protocols = vec![ALPN.to_vec()];
        Ok((TlsAcceptor::from(Arc::new(public)), private))
    }
}

pub async fn run(config: RelayConfig) -> Result<()> {
    let (acceptor, private) = config.acceptors()?;
    let config = Arc::new(config);
    let listener = TcpListener::bind(config.listen).await?;
    let private_listener =
        TcpListener::bind(SocketAddr::new(config.listen.ip(), uplink::PORT)).await?;
    let separate = if config.listen.port() == 443 {
        None
    } else {
        Some(TcpListener::bind(SocketAddr::new(config.listen.ip(), 24443)).await?)
    };
    let stun = UdpSocket::bind(config.stun).await?;
    let mut connections = tokio::task::JoinSet::new();
    let shutdown = tokio::signal::ctrl_c();
    let binding = serve_stun(stun);
    let link = Link::default();
    let site = link.serve(private_listener, private);
    tokio::pin!(shutdown, binding, site);
    loop {
        tokio::select! {
            result = &mut shutdown => break result?,
            result = &mut binding => return result,
            result = &mut site => return result,
            _ = connections.join_next(), if !connections.is_empty() => {}
            incoming = accept_control(&separate) => {
                let (stream,_)=incoming?;
                if connections.len()<uplink::STREAMS as usize {
                    connections.spawn(control(stream,link.clone(), Vec::new()));
                }
            }
            incoming = listener.accept() => {
                let (stream, _) = incoming?;
                if connections.len() < uplink::STREAMS as usize {
                    connections.spawn(route_connection(stream, acceptor.clone(), config.clone(),link.clone()));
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

async fn accept_control(
    listener: &Option<TcpListener>,
) -> std::io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

async fn route_connection(
    stream: TcpStream,
    acceptor: TlsAcceptor,
    config: Arc<RelayConfig>,
    link: Link,
) -> Result<()> {
    stream.set_nodelay(true)?;
    let pending = if config.listen.port() == 443 {
        let (start, prefix) = tokio::time::timeout(uplink::HANDSHAKE, classify(stream))
            .await
            .map_err(|_| Error::Cancelled)??;
        if !start
            .client_hello()
            .alpn()
            .is_some_and(|mut values| values.any(|p| p == ALPN))
        {
            let StartHandshake { io, .. } = start;
            return control(io, link, prefix).await;
        }
        start.into_stream(acceptor.config().clone())
    } else {
        acceptor.accept(stream)
    };
    let stream = tokio::time::timeout(uplink::HANDSHAKE, pending)
        .await
        .map_err(|_| Error::Cancelled)??;
    forward(stream, config, link).await
}

async fn control(mut stream: TcpStream, link: Link, prefix: Vec<u8>) -> Result<()> {
    stream.set_nodelay(true)?;
    let mut target = link.open(CONTROL).await?;
    target.write_all(&prefix).await?;
    drop(prefix);
    tokio::io::copy_bidirectional(&mut stream, &mut target).await?;
    Ok(())
}

// rustls handles fragmented ClientHellos. For control connections replay all
// consumed bytes to the site, including any data read past the ClientHello.
async fn classify(stream: TcpStream) -> Result<(StartHandshake<TcpStream>, Vec<u8>)> {
    const MAX_HELLO_PREFIX: usize = 128 * 1024;
    let mut prefix = Vec::with_capacity(2048);
    let mut overflow = false;
    let reader = InspectReader::new(stream, |chunk: &[u8]| {
        if chunk.len() <= MAX_HELLO_PREFIX - prefix.len() {
            prefix.extend_from_slice(chunk);
        } else {
            overflow = true;
        }
    });
    let StartHandshake { accepted, io, .. } =
        LazyConfigAcceptor::new(Default::default(), reader).await?;
    let stream = io.into_inner();
    if overflow {
        return Err(Error::Protocol);
    }
    Ok((StartHandshake::from_parts(accepted, stream), prefix))
}
