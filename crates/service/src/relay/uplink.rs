//! A single authenticated site connection carries independent HTTP/2 CONNECT streams.
//! The site initiates TLS. Only the paired VPS may request either fixed destination.
use super::{RelayConfig, transport};
use axum::body::Body;
use hyper::{Method, Request, client::conn::http2, upgrade::Upgraded};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use netgo_domain::{Error, Result};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

pub(super) const PORT: u16 = 27000;
pub(super) const ALPN: &[u8] = b"ng-site-h2-v1";
pub(super) const HANDSHAKE: Duration = Duration::from_secs(6);
pub(super) const STREAMS: u32 = 256;
pub(super) const KEEPALIVE: Duration = Duration::from_secs(15);
pub(super) const CONTROL: &str = "control.netgo:443";
pub(super) const WIREGUARD: &str = "gateway.netgo:18500";

pub(super) fn roots(pem: &str) -> Result<RootCertStore> {
    let mut trust = RootCertStore::empty();
    trust
        .add(CertificateDer::from_pem_slice(pem.as_bytes()).map_err(transport)?)
        .map_err(transport)?;
    Ok(trust)
}

pub(super) fn acceptor(
    config: &RelayConfig,
    certificates: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<TlsAcceptor> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots(&config.client_certificate)?),
        provider.clone(),
    )
    .build()
    .map_err(transport)?;
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(transport)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certificates, key)
        .map_err(transport)?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    Ok(TlsAcceptor::from(Arc::new(tls)))
}

#[cfg(test)]
mod tests;

type Sender = http2::SendRequest<Body>;

#[derive(Clone, Default)]
pub(super) struct Link(watch::Sender<Option<Sender>>);

impl Link {
    pub(super) async fn serve(&self, listener: TcpListener, accept: TlsAcceptor) -> Result<()> {
        let mut pending = JoinSet::new();
        let mut active = JoinSet::new();
        loop {
            tokio::select! {
                stream=listener.accept(), if pending.len()<16 =>{
                    let (stream,_) = stream?;
                    let tls=accept.clone();
                    pending.spawn(timeout(HANDSHAKE, connect(stream,tls)));
                }
                ready=pending.join_next(), if !pending.is_empty()=>{
                    let Some(Ok(Ok(Ok((sender, driver))))) = ready else {continue};
                    // Replace an old connection only after mutual authentication.
                    active.shutdown().await;
                    self.0.send_replace(Some(sender));
                    active.spawn(driver);
                    tracing::info!("paired site connected");
                }
                _=active.join_next(), if !active.is_empty()=>{
                    self.0.send_replace(None);
                    tracing::info!("paired site disconnected");
                }
            }
        }
    }

    pub(super) async fn open(&self, target: &'static str) -> Result<TokioIo<Upgraded>> {
        let mut sender = self
            .0
            .borrow()
            .clone()
            .ok_or(Error::Unavailable("site_offline"))?;
        timeout(HANDSHAKE, async {
            sender.ready().await.map_err(transport)?;
            let request = Request::builder()
                .method(Method::CONNECT)
                .uri(target)
                .body(Body::empty())
                .map_err(transport)?;
            let response = sender.send_request(request).await.map_err(transport)?;
            if !response.status().is_success() {
                return Err(Error::Unavailable("site_busy"));
            }
            Ok(TokioIo::new(
                hyper::upgrade::on(response).await.map_err(transport)?,
            ))
        })
        .await
        .map_err(|_| Error::Unavailable("site_timeout"))?
    }
}

async fn connect(
    stream: TcpStream,
    accept: TlsAcceptor,
) -> Result<(
    Sender,
    impl Future<Output = std::result::Result<(), hyper::Error>>,
)> {
    stream.set_nodelay(true)?;
    let stream = accept.accept(stream).await?;
    if stream.get_ref().1.alpn_protocol() != Some(ALPN) {
        return Err(Error::Protocol);
    }
    http2::Builder::new(TokioExecutor::new())
        .timer(TokioTimer::new())
        .keep_alive_interval(KEEPALIVE)
        .keep_alive_timeout(HANDSHAKE)
        .keep_alive_while_idle(true)
        .initial_max_send_streams(STREAMS as usize)
        .max_header_list_size(4096)
        .max_send_buf_size(128 * 1024)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(transport)
}
