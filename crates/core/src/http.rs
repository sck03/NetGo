//! HTTPS connection pool with canonical TLS identity and separately selected dial addresses.
use bytes::Bytes;
use ed25519_dalek::SigningKey;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, client::conn::http1::SendRequest};
use hyper_util::rt::TokioIo;
use netgo_domain::{Error, PROTOCOL, Profile, Result, crypto, now};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, Semaphore},
    task::JoinHandle,
};
use tokio_rustls::TlsConnector;

struct Connection {
    sender: SendRequest<Full<Bytes>>,
    task: JoinHandle<()>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}
const MAX_CONNECTIONS: usize = 8;
type Credentials = (Arc<str>, Arc<SigningKey>);
#[derive(Default)]
struct Pool {
    idle: Vec<Connection>,
    epoch: u64,
    closed: bool,
    credentials: Option<Credentials>,
}
impl Pool {
    fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.idle.clear();
    }
    fn recycle(&mut self, epoch: u64, connection: Connection) {
        if !self.closed
            && epoch == self.epoch
            && !connection.sender.is_closed()
            && self.idle.len() < MAX_CONNECTIONS
        {
            self.idle.push(connection);
        }
    }
}
/// Share the canonical TLS identity across all candidate socket addresses.
pub(crate) struct Dialer {
    authority: String,
    site: String,
    candidates: Vec<netgo_domain::Candidate>,
    server_name: ServerName<'static>,
    tls: TlsConnector,
    #[cfg(unix)]
    factory: Arc<dyn crate::network::TunFactory>,
}

/// Publish both ports together. Switching only the TCP socket leaves renewal
/// probing the previous entry, even when the gateway and relay share one IP.
#[derive(Clone, Copy)]
struct Endpoint {
    control: SocketAddr,
    stun_port: u16,
}

pub(crate) struct Transport {
    dialer: Arc<Dialer>,
    endpoint: std::sync::RwLock<Endpoint>,
    pool: Mutex<Pool>,
    slots: Semaphore,
    clock: std::sync::Mutex<(i64, u64)>,
}
impl Dialer {
    pub fn new(
        profile: &Profile,
        factory: Arc<dyn crate::network::TunFactory>,
    ) -> Result<Arc<Self>> {
        #[cfg(not(unix))]
        let _ = factory;
        let origin =
            url::Url::parse(&profile.origin).map_err(|_| Error::Invalid("invalid_origin"))?;
        let server_name = match origin.host() {
            Some(url::Host::Ipv6(ip)) => ServerName::IpAddress(ip.into()),
            Some(url::Host::Ipv4(ip)) => ServerName::IpAddress(ip.into()),
            Some(url::Host::Domain(name)) => ServerName::try_from(name.to_owned())
                .map_err(|_| Error::Invalid("invalid_origin"))?,
            None => return Err(Error::Invalid("invalid_origin")),
        };
        let mut roots = rustls::RootCertStore::empty();
        if profile.ca.is_empty() {
            let native = rustls_native_certs::load_native_certs();
            for certificate in native.certs {
                roots
                    .add(certificate)
                    .map_err(|e| Error::Transport(e.to_string()))?;
            }
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        } else {
            for certificate in CertificateDer::pem_slice_iter(profile.ca.as_bytes()) {
                roots
                    .add(certificate.map_err(|e| Error::Transport(e.to_string()))?)
                    .map_err(|e| Error::Transport(e.to_string()))?;
            }
        }
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Transport(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Ok(Arc::new(Self {
            authority: origin.authority().to_owned(),
            site: profile.id.clone(),
            candidates: profile.candidates.clone(),
            server_name,
            tls: TlsConnector::from(Arc::new(tls)),
            #[cfg(unix)]
            factory,
        }))
    }
    // All candidates share one TLS policy. A health probe never carries
    // credentials, and a different site's reply cannot change the pool.
    pub async fn probe(self: &Arc<Self>) -> Result<Arc<Transport>> {
        let mut jobs = tokio::task::JoinSet::new();
        for candidate in &self.candidates {
            let candidate = candidate.clone();
            let site = self.site.clone();
            let dialer = self.clone();
            jobs.spawn(async move {
                if candidate.kind == "auxiliary" {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
                let addresses = tokio::net::lookup_host(&candidate.address)
                    .await
                    .map_err(|e| Error::Transport(e.to_string()))?;
                for address in addresses {
                    let transport = dialer.at(Endpoint {
                        control: address,
                        stun_port: candidate.stun_port,
                    });
                    if let Ok(Ok(health)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        transport.call("GET", "/netgo/v5/health", None, ""),
                    )
                    .await
                    {
                        if health["protocol"] != PROTOCOL || health["site_id"] != site {
                            return Err(Error::Protocol);
                        }
                        let seconds = health["server_unix"].as_i64().ok_or(Error::Protocol)?;
                        transport.anchor(seconds);
                        return Ok(transport);
                    }
                }
                Err(Error::Unavailable("control_unavailable"))
            });
        }
        while let Some(result) = jobs.join_next().await {
            if let Ok(Ok(transport)) = result {
                return Ok(transport);
            }
        }
        Err(Error::Unavailable("control_unavailable"))
    }

    fn at(self: &Arc<Self>, endpoint: Endpoint) -> Arc<Transport> {
        Arc::new(Transport {
            dialer: self.clone(),
            endpoint: std::sync::RwLock::new(endpoint),
            pool: Mutex::new(Pool::default()),
            slots: Semaphore::new(MAX_CONNECTIONS),
            clock: std::sync::Mutex::new((now().timestamp(), crate::clock::millis())),
        })
    }
}

impl Transport {
    async fn dial(&self) -> Result<Connection> {
        let address = self.address();
        let socket = if address.is_ipv4() {
            tokio::net::TcpSocket::new_v4()?
        } else {
            tokio::net::TcpSocket::new_v6()?
        };
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            self.dialer.factory.protect_socket(socket.as_raw_fd())?;
        }
        let stream = socket
            .connect(address)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        stream.set_nodelay(true)?;
        let tls = self
            .dialer
            .tls
            .connect(self.dialer.server_name.clone(), stream)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        let task = tokio::spawn(async move {
            let _ = connection.await;
        });
        Ok(Connection { sender, task })
    }
    pub async fn credentials(&self, token: String, key: Arc<SigningKey>) {
        let mut pool = self.pool.lock().await;
        if !pool.closed {
            pool.credentials = Some((token.into(), key));
        }
    }
    pub fn anchor(&self, seconds: i64) {
        if let Ok(mut clock) = self.clock.lock() {
            *clock = (seconds, crate::clock::millis());
        }
    }
    pub fn server_now(&self) -> chrono::DateTime<chrono::Utc> {
        let seconds = self
            .clock
            .lock()
            .map(|clock| clock.0 + crate::clock::millis().saturating_sub(clock.1) as i64 / 1000)
            .unwrap_or_else(|_| now().timestamp());
        chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_else(now)
    }
    fn timestamp(&self) -> String {
        self.server_now().timestamp().to_string()
    }
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        idempotency: &str,
    ) -> Result<Value> {
        if !path.starts_with("/netgo/v5/") || path.contains(['\r', '\n', '#']) {
            return Err(Error::Invalid("invalid_control_path"));
        }
        let bytes = body
            .map(|v| serde_json::to_vec(&v))
            .transpose()?
            .unwrap_or_default();
        if bytes.len() > netgo_domain::MAX_CONTROL_BODY_BYTES {
            return Err(Error::Invalid("request_too_large"));
        }
        tokio::time::timeout(Duration::from_secs(15), async {
            let _slot = self.slots.acquire().await.map_err(|_| Error::Cancelled)?;
            let (epoch, credentials, idle) = {
                let mut pool = self.pool.lock().await;
                if pool.closed {
                    return Err(Error::Cancelled);
                }
                let idle = std::iter::from_fn(|| pool.idle.pop()).find(|c| !c.sender.is_closed());
                (pool.epoch, pool.credentials.clone(), idle)
            };
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("Host", &self.dialer.authority)
                .header("Content-Type", "application/json")
                .header("X-NetGo-Protocol", PROTOCOL.to_string());
            if !idempotency.is_empty() {
                request = request.header("Idempotency-Key", idempotency);
            }
            if let Some((token, key)) = credentials {
                let stamp = self.timestamp();
                let nonce = crypto::id();
                request = request
                    .header("Authorization", format!("Bearer {token}"))
                    .header("X-NetGo-Time", &stamp)
                    .header("X-NetGo-Nonce", &nonce)
                    .header(
                        "X-NetGo-Signature",
                        crypto::sign(
                            &key,
                            crypto::request_message(method, path, &stamp, &nonce, &bytes, &token)
                                .as_bytes(),
                        ),
                    );
            }
            let request = request
                .body(Full::new(Bytes::from(bytes)))
                .map_err(|_| Error::Invalid("invalid_control_request"))?;
            let mut connection = match idle {
                Some(connection) => connection,
                None => self.dial().await?,
            };
            connection
                .sender
                .ready()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            let response = connection
                .sender
                .send_request(request)
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            let status = response.status();
            let version = response
                .headers()
                .get("X-NetGo-Protocol")
                .and_then(|v| v.to_str().ok());
            if version.and_then(|s| s.parse::<u32>().ok()) != Some(PROTOCOL) {
                return Err(Error::Protocol);
            }
            let bytes = Limited::new(response.into_body(), 1_048_576)
                .collect()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?
                .to_bytes();
            let value: Value = serde_json::from_slice(&bytes)?;
            self.pool.lock().await.recycle(epoch, connection);
            if status.is_success() {
                return Ok(value);
            }
            Err(Error::remote(
                value["error"].as_str().unwrap_or("control_request_failed"),
            ))
        })
        .await
        .map_err(|_| Error::Unavailable("control_timeout"))?
    }
    pub async fn close(&self) {
        self.slots.close();
        let mut pool = self.pool.lock().await;
        pool.closed = true;
        pool.invalidate();
        pool.credentials.take();
    }
    pub async fn reset(&self) {
        self.pool.lock().await.invalidate();
    }
    pub async fn reselect(&self) -> Result<()> {
        let selected = tokio::time::timeout(Duration::from_secs(5), self.dialer.probe())
            .await
            .map_err(|_| Error::Unavailable("control_timeout"))??;
        let mut pool = self.pool.lock().await;
        if pool.closed {
            return Err(Error::Cancelled);
        }
        pool.invalidate();
        *self.endpoint.write().unwrap_or_else(|e| e.into_inner()) = selected.selected_endpoint();
        self.anchor(selected.server_now().timestamp());
        Ok(())
    }
    fn selected_endpoint(&self) -> Endpoint {
        *self.endpoint.read().unwrap_or_else(|e| e.into_inner())
    }
    pub fn address(&self) -> SocketAddr {
        self.selected_endpoint().control
    }
    pub fn stun_address(&self) -> SocketAddr {
        let Endpoint {
            mut control,
            stun_port,
        } = self.selected_endpoint();
        control.set_port(stun_port);
        control
    }
}
