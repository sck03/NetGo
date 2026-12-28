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
pub struct Transport {
    profile: Profile,
    address: SocketAddr,
    tls: TlsConnector,
    pool: Mutex<Vec<Connection>>,
    slots: Semaphore,
    token: Mutex<String>,
    key: Mutex<Option<Arc<SigningKey>>>,
    clock: std::sync::Mutex<(i64, u64)>,
    protection: std::sync::Mutex<Option<Arc<dyn Fn(i32) -> Result<()> + Send + Sync>>>,
}
impl Transport {
    pub fn new(profile: Profile, address: SocketAddr) -> Result<Arc<Self>> {
        profile.validate()?;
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
            profile,
            address,
            tls: TlsConnector::from(Arc::new(tls)),
            pool: Mutex::new(vec![]),
            slots: Semaphore::new(8),
            token: Mutex::new(String::new()),
            key: Mutex::new(None),
            clock: std::sync::Mutex::new((now().timestamp(), crate::clock::millis())),
            protection: std::sync::Mutex::new(None),
        }))
    }
    async fn connection(&self) -> Result<Connection> {
        if let Some(connection) = self.pool.lock().await.pop() {
            return Ok(connection);
        }
        let socket = if self.address.is_ipv4() {
            tokio::net::TcpSocket::new_v4()?
        } else {
            tokio::net::TcpSocket::new_v6()?
        };
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            if let Some(protect) = self.protection.lock().ok().and_then(|v| v.clone()) {
                protect(socket.as_raw_fd())?;
            }
        }
        let stream = socket
            .connect(self.address)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        stream.set_nodelay(true)?;
        let origin =
            url::Url::parse(&self.profile.origin).map_err(|_| Error::Invalid("invalid_origin"))?;
        let name = ServerName::try_from(
            origin
                .host_str()
                .ok_or(Error::Invalid("invalid_origin"))?
                .to_owned(),
        )
        .map_err(|_| Error::Invalid("invalid_origin"))?;
        let tls = self
            .tls
            .connect(name, stream)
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
        *self.token.lock().await = token;
        *self.key.lock().await = Some(key);
    }
    pub fn protection(&self, callback: Arc<dyn Fn(i32) -> Result<()> + Send + Sync>) {
        if let Ok(mut protection) = self.protection.lock() {
            *protection = Some(callback);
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
        if !path.starts_with("/netgo/v3/") || path.contains(['\r', '\n', '#']) {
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
            let token = self.token.lock().await.clone();
            let key = self.key.lock().await.clone();
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header(
                    "Host",
                    url::Url::parse(&self.profile.origin)
                        .map_err(|_| Error::Invalid("invalid_origin"))?
                        .authority(),
                )
                .header("Content-Type", "application/json")
                .header("X-NetGo-Protocol", PROTOCOL.to_string());
            if !idempotency.is_empty() {
                request = request.header("Idempotency-Key", idempotency);
            }
            if !token.is_empty() {
                let key = key.ok_or(Error::Unauthorized)?;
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
            let mut connection = self.connection().await?;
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
            if version != Some("3") {
                return Err(Error::Protocol);
            }
            let bytes = Limited::new(response.into_body(), 1_048_576)
                .collect()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?
                .to_bytes();
            let value: Value = serde_json::from_slice(&bytes)?;
            if self.pool.lock().await.len() < 8 {
                self.pool.lock().await.push(connection);
            }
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
        self.pool.lock().await.clear();
        self.token.lock().await.clear();
        self.key.lock().await.take();
    }
    pub async fn reset(&self) {
        self.pool.lock().await.clear();
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}
