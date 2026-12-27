//! TLS WireGuard forwarding and shared-443 routing. Inner packets remain WireGuard encrypted.
use netgo_domain::{Error, RelayToken, Result, crypto, now};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};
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
async fn read<R: AsyncRead + Unpin>(reader: &mut R) -> Result<(u8, Vec<u8>)> {
    let kind = reader.read_u8().await?;
    let length = reader.read_u32().await? as usize;
    if length > 65536 || kind > 2 {
        return Err(Error::Invalid("invalid_relay_frame"));
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).await?;
    Ok((kind, bytes))
}
async fn write<W: AsyncWrite + Unpin>(writer: &mut W, kind: u8, bytes: &[u8]) -> Result<()> {
    if bytes.len() > 65536 {
        return Err(Error::Invalid("invalid_relay_frame"));
    }
    writer.write_u8(kind).await?;
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(bytes).await?;
    Ok(())
}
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
    let (kind, bytes) = tokio::time::timeout(Duration::from_secs(5), read(&mut reader))
        .await
        .map_err(|_| Error::Cancelled)??;
    if kind != 0 {
        return Err(Error::Unauthorized);
    }
    let mut expires = authenticate(&config, &bytes)?;
    write(&mut writer, 2, b"ok").await?;
    let socket = UdpSocket::bind(if config.wireguard.is_ipv4() {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    })
    .await?;
    socket.connect(config.wireguard).await?;
    let mut packet = vec![0; 65536];
    loop {
        tokio::select! {
            frame=read(&mut reader)=>{let (kind,bytes)=frame?;match kind{0=>{expires=authenticate(&config,&bytes)?;write(&mut writer,2,b"ok").await?},1=>{if bytes.len()<4{return Err(Error::Invalid("invalid_wireguard_packet"));}socket.send(&bytes).await?;},2=>write(&mut writer,2,b"pong").await?,_=>return Err(Error::Invalid("invalid_relay_frame"))}},
            received=socket.recv(&mut packet)=>{let length=received?;write(&mut writer,1,&packet[..length]).await?;},
            _=tokio::time::sleep(Duration::from_millis(250))=>if now().timestamp_millis()>=expires{return Err(Error::Unauthorized);}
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
    let semaphore = Arc::new(tokio::sync::Semaphore::new(256));
    let stun = UdpSocket::bind(config.stun).await?;
    let stun_task = tokio::spawn(async move {
        let mut bytes = [0; 256];
        loop {
            let Ok((length, address)) = stun.recv_from(&mut bytes).await else {
                break;
            };
            if let Some(reply) = stun_response(&bytes[..length], address) {
                let _ = stun.send_to(&reply, address).await;
            }
        }
    });
    loop {
        tokio::select! {_=tokio::signal::ctrl_c()=>break,incoming=listener.accept()=>{let (mut stream,_)=incoming?;let Ok(permit)=semaphore.clone().try_acquire_owned()else{continue};let config=config.clone();let acceptor=acceptor.clone();tokio::spawn(async move{let _permit=permit;let mut bytes=vec![0;65536];let route=tokio::time::timeout(Duration::from_secs(5),async{loop{let length=stream.peek(&mut bytes).await?;if length==0{return Ok::<_,std::io::Error>(false);}if let Some(route)=is_relay(&bytes[..length]){return Ok(route);}tokio::time::sleep(Duration::from_millis(5)).await;}}).await;
            if matches!(route,Ok(Ok(true))){let _=forward(stream,acceptor,config).await;}else if matches!(route,Ok(Ok(false))){if let Ok(mut target)=TcpStream::connect(config.control).await{let _=tokio::io::copy_bidirectional(&mut stream,&mut target).await;}}
        });}}
    }
    stun_task.abort();
    let _ = stun_task.await;
    Ok(())
}
fn stun_response(bytes: &[u8], address: SocketAddr) -> Option<Vec<u8>> {
    if bytes.len() != 20 || bytes[..2] != [0, 1] || bytes[4..8] != [0x21, 0x12, 0xa4, 0x42] {
        return None;
    }
    let IpAddr::V4(ip) = address.ip() else {
        return None;
    };
    let mut output = vec![1, 1, 0, 12, 0x21, 0x12, 0xa4, 0x42];
    output.extend_from_slice(&bytes[8..20]);
    output.extend_from_slice(&[0, 0x20, 0, 8, 0, 1]);
    output.extend_from_slice(&(address.port() ^ 0x2112).to_be_bytes());
    for (a, b) in ip.octets().iter().zip([0x21, 0x12, 0xa4, 0x42]) {
        output.push(a ^ b);
    }
    Some(output)
}
