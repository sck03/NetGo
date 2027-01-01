//! LAN side of the paired relay. Connections cannot select a host, IP or port.
use super::{transport, uplink::*};
use axum::body::Body;
use hyper::{
    Method, Request, Response, StatusCode, body::Incoming, server::conn::http2,
    service::service_fn, upgrade::OnUpgrade,
};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use netgo_domain::{Error, Result, ServerConfig};
use netgo_network::relay::{Reader, write};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use std::{convert::Infallible, net::SocketAddr, path::Path, sync::Arc, time::Duration};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_rustls::TlsConnector;

pub(crate) const IDENTITY: &str = "uplink.json";

#[derive(serde::Serialize, serde::Deserialize, zeroize::ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub(crate) struct SiteIdentity {
    pub certificate: String,
    key: String,
}
impl SiteIdentity {
    pub(crate) fn generate() -> Result<Self> {
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["site.netgo".to_owned()]).map_err(transport)?;
        Ok(Self {
            certificate: cert.pem(),
            key: signing_key.serialize_pem(),
        })
    }
    pub(super) fn connector(&self, ca: &str) -> Result<TlsConnector> {
        let certificate =
            CertificateDer::from_pem_slice(self.certificate.as_bytes()).map_err(transport)?;
        let key = PrivateKeyDer::from_pem_slice(self.key.as_bytes()).map_err(transport)?;
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(transport)?
        .with_root_certificates(roots(ca)?)
        .with_client_auth_cert(vec![certificate], key)
        .map_err(transport)?;
        config.alpn_protocols = vec![ALPN.to_vec()];
        Ok(TlsConnector::from(Arc::new(config)))
    }
}

pub struct SiteLink {
    pub(super) relay: SocketAddr,
    pub(super) control: SocketAddr,
    pub(super) gateway: SocketAddr,
    pub(super) connector: TlsConnector,
}

impl SiteLink {
    pub fn load(path: &Path, config: &ServerConfig) -> Result<Option<Self>> {
        let Some(endpoint) = config.site.relays.first() else {
            return Ok(None);
        };
        let path = path.with_file_name(IDENTITY);
        if std::fs::metadata(&path)?.len() > 32768 {
            return Err(Error::Invalid("invalid_site_identity"));
        }
        let bytes = zeroize::Zeroizing::new(std::fs::read(path)?);
        let identity: SiteIdentity = serde_json::from_slice(&bytes)?;
        Ok(Some(Self {
            relay: SocketAddr::new(endpoint.address.ip(), PORT),
            control: config.listen,
            gateway: SocketAddr::new(config.listen.ip(), config.gateway_port()),
            connector: identity.connector(&endpoint.ca)?,
        }))
    }

    pub async fn run(self, report: fn(&str)) {
        let mut backoff = 1;
        report("正在连接中继");
        loop {
            let started = tokio::time::Instant::now();
            if let Err(error) = self.session(report).await {
                tracing::warn!(%error,"paired relay unavailable");
            }
            report("中继上行已断开，等待重试");
            if started.elapsed() >= KEEPALIVE {
                backoff = 1;
            }
            sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(30);
        }
    }

    pub(super) async fn session(&self, report: fn(&str)) -> Result<()> {
        let stream = timeout(HANDSHAKE, async {
            let tcp = TcpStream::connect(self.relay).await?;
            tcp.set_nodelay(true)?;
            self.connector
                .connect(ServerName::IpAddress(self.relay.ip().into()), tcp)
                .await
        })
        .await
        .map_err(|_| Error::Unavailable("site_timeout"))??;
        if stream.get_ref().1.alpn_protocol() != Some(ALPN) {
            return Err(Error::Protocol);
        }
        report("中继上行 TLS 已连接");
        let (send, mut requests) = mpsc::channel(32);
        let mut tasks = JoinSet::new();
        let connection = http2::Builder::new(TokioExecutor::new())
            .timer(TokioTimer::new())
            .keep_alive_interval(KEEPALIVE)
            .keep_alive_timeout(HANDSHAKE)
            .max_header_list_size(4096)
            .max_send_buf_size(128 * 1024)
            .max_concurrent_streams(STREAMS)
            .serve_connection(
                TokioIo::new(stream),
                service_fn(move |request| {
                    std::future::ready(Ok::<_, Infallible>(route(request, &send)))
                }),
            );
        tokio::pin!(connection);
        loop {
            tokio::select! {
                result=&mut connection=>return result.map_err(transport),
                _=tasks.join_next(),if !tasks.is_empty()=>{}
                Some((target,upgrade))=requests.recv(),if tasks.len()<STREAMS as usize=>{
                    let (control,gateway)=(self.control,self.gateway);
                    tasks.spawn(async move {
                        let mut stream=TokioIo::new(upgrade.await.map_err(transport)?);
                        match target {
                            Target::Control=>{
                                let mut local=timeout(HANDSHAKE,TcpStream::connect(control)).await.map_err(|_|Error::Cancelled)??;
                                local.set_nodelay(true)?;
                                tokio::io::copy_bidirectional(&mut stream,&mut local).await?;
                                Ok(())
                            }
                            Target::WireGuard=>datagrams(stream,gateway).await,
                        }
                    });
                }
            }
        }
    }
}

enum Target {
    Control,
    WireGuard,
}
fn route(
    mut request: Request<Incoming>,
    send: &mpsc::Sender<(Target, OnUpgrade)>,
) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    let authority = request.uri().authority().map(|value| value.as_str());
    let target = match (request.method(), authority) {
        (&Method::CONNECT, Some(CONTROL)) => Target::Control,
        (&Method::CONNECT, Some(WIREGUARD)) => Target::WireGuard,
        _ => {
            *response.status_mut() = StatusCode::FORBIDDEN;
            return response;
        }
    };
    if send
        .try_send((target, hyper::upgrade::on(&mut request)))
        .is_err()
    {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    response
}

async fn datagrams(stream: TokioIo<hyper::upgrade::Upgraded>, gateway: SocketAddr) -> Result<()> {
    let mut bind = gateway;
    bind.set_port(0);
    let socket = UdpSocket::bind(bind).await?;
    socket.connect(gateway).await?;
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut frames = Reader::default();
    let mut packet = vec![0; netgo_network::MAX_DATAGRAM_BYTES];
    loop {
        tokio::select! {
            frame=frames.read(&mut reader)=>{
                let (kind,bytes)=frame?;
                if kind!=1 || bytes.len()<4{return Err(Error::Protocol);}
                socket.send(bytes).await?;
            }
            received=socket.recv(&mut packet)=>{
                write(&mut writer,1,&packet[..received?]).await?;
            }
        }
    }
}
