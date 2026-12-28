//! Pinned TLS 1.3 and bounded NGR5 framing. Only complete pictures reach a decoder.
use ed25519_dalek::{SigningKey, pkcs8::EncodePrivateKey};
use netgo_domain::{Error, Result};
use rustls::{
    DigitallySignedStruct, DistinguishedName, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};
pub const HELLO: u32 = 1;
pub const CHALLENGE: u32 = 2;
pub const PROOF: u32 = 3;
pub const ACCEPTED: u32 = 4;
pub const VIDEO: u32 = 5;
pub const INPUT: u32 = 6;
pub const RENEW: u32 = 7;
pub const CLOSE: u32 = 8;
pub const PING: u32 = 9;
pub const AUDIO: u32 = 10;
pub const COMMAND: u32 = 11;
pub const RESPONSE: u32 = 12;
pub const INPUT_RESULT: u32 = 13;
pub const INPUT_RELEASE: u32 = 14;
pub const KEYFRAME: u32 = 15;
pub const FRAGMENT: u32 = 16;
pub const FILE_WRITE: u32 = 17;
pub const FILE_DATA: u32 = 18;
pub const FILE_METADATA: usize = 1024;
pub const MAX_PICTURE: usize = 4 * 1024 * 1024;
pub const FRAGMENT_BYTES: usize = 32768;
#[derive(Clone, Debug)]
pub struct Message {
    pub kind: u32,
    pub body: Vec<u8>,
}
impl Message {
    pub fn json(kind: u32, value: &serde_json::Value) -> Result<Self> {
        Ok(Self {
            kind,
            body: serde_json::to_vec(value)?,
        })
    }
    pub fn value(&self) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.body).map_err(Into::into)
    }
}
fn key(certificate: &CertificateDer<'_>) -> std::result::Result<[u8; 32], rustls::Error> {
    let (_, certificate) = x509_parser::parse_x509_certificate(certificate.as_ref())
        .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
    if certificate.public_key().algorithm.algorithm.to_string() != "1.3.101.112" {
        return Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadEncoding,
        ));
    }
    let bytes: [u8; 32] = certificate
        .public_key()
        .subject_public_key
        .data
        .as_ref()
        .try_into()
        .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
    if bytes == [0; 32] {
        return Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadEncoding,
        ));
    }
    Ok(bytes)
}
#[derive(Debug)]
struct Pin {
    expected: [u8; 32],
    provider: Arc<rustls::crypto::CryptoProvider>,
}
impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if key(end)? != self.expected {
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}
#[derive(Debug)]
struct DeviceVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}
impl ClientCertVerifier for DeviceVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        key(end)?;
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}
fn certificate(
    signing: &SigningKey,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let bytes = signing
        .to_pkcs8_der()
        .map_err(|e| Error::Transport(e.to_string()))?;
    let key = rcgen::KeyPair::from_pkcs8_der_and_sign_algo(
        &PrivatePkcs8KeyDer::from(bytes.as_bytes()),
        &rcgen::PKCS_ED25519,
    )
    .map_err(|e| Error::Transport(e.to_string()))?;
    let params = rcgen::CertificateParams::new(vec!["netgo-remote".into()])
        .map_err(|e| Error::Transport(e.to_string()))?;
    let certificate = params
        .self_signed(&key)
        .map_err(|e| Error::Transport(e.to_string()))?;
    Ok((
        vec![certificate.der().clone()],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(bytes.as_bytes().to_vec())),
    ))
}
pub struct Connection {
    pub stream: TlsStream<TcpStream>,
    pub channel: [u8; 32],
    pub peer: [u8; 32],
}
impl Connection {
    pub async fn connect(
        address: SocketAddr,
        host: [u8; 32],
        identity: Option<&SigningKey>,
    ) -> Result<Self> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| Error::Transport(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pin {
                expected: host,
                provider,
            }));
        let tls = if let Some(identity) = identity {
            let (certificate, key) = certificate(identity)?;
            builder
                .with_client_auth_cert(certificate, key)
                .map_err(|e| Error::Transport(e.to_string()))?
        } else {
            builder.with_no_client_auth()
        };
        let stream = TcpStream::connect(address)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        stream.set_nodelay(true)?;
        let stream = TlsConnector::from(Arc::new(tls))
            .connect(ServerName::IpAddress(address.ip().into()), stream)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        let mut channel = [0; 32];
        stream
            .get_ref()
            .1
            .export_keying_material(&mut channel, b"EXPORTER-NetGo-remote-v1", None)
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(Self {
            stream: stream.into(),
            channel,
            peer: host,
        })
    }
}
pub struct Listener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}
impl Listener {
    pub async fn bind(address: SocketAddr, identity: &SigningKey, direct: bool) -> Result<Self> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| Error::Transport(e.to_string()))?;
        let builder = if direct {
            builder.with_client_cert_verifier(Arc::new(DeviceVerifier { provider }))
        } else {
            builder.with_no_client_auth()
        };
        let (certificate, key) = certificate(identity)?;
        let tls = builder
            .with_single_cert(certificate, key)
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(Self {
            listener: TcpListener::bind(address).await?,
            acceptor: TlsAcceptor::from(Arc::new(tls)),
        })
    }
    pub fn address(&self) -> Result<SocketAddr> {
        self.listener.local_addr().map_err(Into::into)
    }
    pub async fn accept(&self) -> Result<Connection> {
        let (stream, _) = self.listener.accept().await?;
        stream.set_nodelay(true)?;
        let stream = tokio::time::timeout(Duration::from_secs(5), self.acceptor.accept(stream))
            .await
            .map_err(|_| Error::Unavailable("remote_handshake_timeout"))?
            .map_err(|e| Error::Transport(e.to_string()))?;
        let peer = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|v| v.first())
            .map(key)
            .transpose()
            .map_err(|e| Error::Transport(e.to_string()))?
            .unwrap_or([0; 32]);
        let mut channel = [0; 32];
        stream
            .get_ref()
            .1
            .export_keying_material(&mut channel, b"EXPORTER-NetGo-remote-v1", None)
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(Connection {
            stream: stream.into(),
            channel,
            peer,
        })
    }
}
pub async fn send<W: AsyncWrite + Unpin>(writer: &mut W, message: &Message) -> Result<()> {
    send_authorized(writer, message, &|_| true).await
}
async fn send_authorized<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &Message,
    allowed: &(dyn Fn(&Message) -> bool + Send + Sync),
) -> Result<()> {
    validate(message.kind, message.body.len())?;
    let mut header = [0; 12];
    header[..4].copy_from_slice(b"NGR5");
    header[4..8].copy_from_slice(&message.kind.to_be_bytes());
    header[8..12].copy_from_slice(&(message.body.len() as u32).to_be_bytes());
    let started = crate::clock::millis();
    for chunk in std::iter::once(header.as_slice()).chain(message.body.chunks(16384)) {
        if !allowed(message) {
            return Err(Error::Forbidden);
        }
        let write = writer.write_all(chunk);
        tokio::pin!(write);
        loop {
            tokio::select! {
                result = &mut write => { result?; break; },
                _ = tokio::time::sleep(Duration::from_millis(50)) => {
                    if !allowed(message) { return Err(Error::Forbidden); }
                    if crate::clock::millis().saturating_sub(started) > 3000 {
                        return Err(Error::Unavailable("remote_transport_timeout"));
                    }
                }
            }
        }
    }
    Ok(())
}
pub async fn receive<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Message> {
    let mut header = [0; 12];
    reader.read_exact(&mut header[..1]).await?;
    tokio::time::timeout(Duration::from_secs(3), async {
        reader.read_exact(&mut header[1..]).await?;
        if &header[..4] != b"NGR5" {
            return Err(Error::Protocol);
        }
        let kind = u32::from_be_bytes(header[4..8].try_into().expect("header"));
        let length = u32::from_be_bytes(header[8..12].try_into().expect("header")) as usize;
        validate(kind, length)?;
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await?;
        Ok(Message { kind, body })
    })
    .await
    .map_err(|_| Error::Unavailable("remote_transport_timeout"))?
}
fn validate(kind: u32, length: usize) -> Result<()> {
    if !(HELLO..=FILE_DATA).contains(&kind)
        || (matches!(kind, FILE_WRITE | FILE_DATA)
            && !(3..=2 + FILE_METADATA + super::files::CHUNK).contains(&length))
        || length > MAX_PICTURE
        || (kind != VIDEO && length > 65536)
        || (kind == KEYFRAME && length != 0)
        || (kind == FRAGMENT && !(9..=FRAGMENT_BYTES + 8).contains(&length))
    {
        return Err(Error::Invalid("remote_invalid_message"));
    }
    Ok(())
}
pub struct Channels {
    pub urgent: mpsc::Sender<Message>,
    pub bulk: mpsc::Sender<Message>,
    pub incoming: mpsc::Receiver<Result<Message>>,
    tasks: Vec<JoinHandle<()>>,
}
impl Channels {
    pub fn authorized(
        stream: TlsStream<TcpStream>,
        allowed: Arc<dyn Fn(&Message) -> bool + Send + Sync>,
    ) -> Self {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let (urgent, mut high) = mpsc::channel::<Message>(64);
        let (bulk, mut low) = mpsc::channel::<Message>(32);
        let (sender, incoming) = mpsc::channel(32);
        let errors = sender.clone();
        let read = crate::runtime().spawn(async move {
            loop {
                let message = receive(&mut reader).await;
                let ended = message.is_err();
                if sender.send(message).await.is_err() || ended {
                    break;
                }
            }
        });
        let write = crate::runtime().spawn(async move {
            loop {
                let message = tokio::select! {
                    biased;
                    message = high.recv() => message,
                    message = low.recv() => message,
                };
                let Some(message) = message else { break };
                if let Err(error) = send_authorized(&mut writer, &message, allowed.as_ref()).await {
                    let _ = errors.send(Err(error)).await;
                    break;
                }
                if message.kind == CLOSE {
                    break;
                }
            }
        });
        Self {
            urgent,
            bulk,
            incoming,
            tasks: vec![read, write],
        }
    }
    /// Reliable control traffic must be queued before its deadline or reset the session.
    pub async fn send_control(&self, message: Message) -> Result<()> {
        self.urgent
            .send_timeout(message, Duration::from_millis(250))
            .await
            .map_err(|error| match error {
                mpsc::error::SendTimeoutError::Timeout(_) => {
                    Error::Unavailable("remote_control_timeout")
                }
                mpsc::error::SendTimeoutError::Closed(_) => Error::Cancelled,
            })
    }
    pub async fn stop(mut self) {
        if self
            .urgent
            .try_send(Message {
                kind: CLOSE,
                body: vec![],
            })
            .is_ok()
            && let Some(writer) = self.tasks.last_mut()
            && tokio::time::timeout(Duration::from_millis(100), writer)
                .await
                .is_ok()
        {
            self.tasks.pop();
        }
        for task in self.tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
    }
}
impl Drop for Channels {
    fn drop(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }
}
pub async fn send_picture(queue: &mpsc::Sender<Message>, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_PICTURE {
        return Err(Error::Invalid("remote_invalid_video"));
    }
    for (index, fragment) in bytes.chunks(FRAGMENT_BYTES).enumerate() {
        let mut body = Vec::with_capacity(fragment.len() + 8);
        body.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        body.extend_from_slice(&((index * FRAGMENT_BYTES) as u32).to_be_bytes());
        body.extend_from_slice(fragment);
        queue
            .send(Message {
                kind: FRAGMENT,
                body,
            })
            .await
            .map_err(|_| Error::Cancelled)?;
    }
    Ok(())
}
#[derive(Default)]
pub struct Picture {
    bytes: Vec<u8>,
    total: usize,
    started: u64,
}
impl Picture {
    pub fn accept(&mut self, body: &[u8]) -> Result<Option<Vec<u8>>> {
        if body.len() < 9 {
            return Err(Error::Invalid("remote_invalid_fragment"));
        }
        let total = u32::from_be_bytes(body[..4].try_into().expect("fragment")) as usize;
        let offset = u32::from_be_bytes(body[4..8].try_into().expect("fragment")) as usize;
        if total == 0
            || total > MAX_PICTURE
            || offset != self.bytes.len()
            || offset + body.len() - 8 > total
        {
            return Err(Error::Invalid("remote_invalid_fragment"));
        }
        if offset == 0 {
            self.total = total;
            self.started = crate::clock::millis();
            self.bytes.reserve(total);
        } else if self.total != total || crate::clock::millis().saturating_sub(self.started) > 3000
        {
            return Err(Error::Invalid("remote_fragment_timeout"));
        }
        self.bytes.extend_from_slice(&body[8..]);
        if self.bytes.len() == total {
            self.total = 0;
            return Ok(Some(std::mem::take(&mut self.bytes)));
        }
        Ok(None)
    }
}
