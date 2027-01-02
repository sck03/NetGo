//! Pinned TLS 1.3 and bounded NGR9 framing. Only complete pictures reach a decoder.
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
/// Local capture callback tag. Never valid as an on-wire message.
pub const CAPTURE_VIDEO: u32 = 5;
const MAGIC: &[u8; 4] = b"NGR9";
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
/// Initial AV1 readiness; [0] also requests the single live AV1-to-H.264 fallback.
pub const DECODER_READY: u32 = 19;
pub const PERMISSIONS: u32 = 20;
pub const SETTINGS: u32 = 21;
pub const CONFIGURE: u32 = 22;
/// Empty, once per handshake, before the host opens an interactive prompt.
pub const CONSENT_PENDING: u32 = 23;
/// Only a pinned direct host can request the optional one-use credential.
pub const ACCESS_REQUEST: u32 = 24;
const ACCESS_PASSWORD: u32 = 25;
pub use netgo_domain::media::MAX_PICTURE;
// Bound the non-preemptible part of a picture before rechecking control traffic.
pub const FRAGMENT_BYTES: usize = 16 * 1024;
#[derive(Clone, Debug)]
pub struct Message {
    pub kind: u32,
    pub body: Vec<u8>,
}
impl Message {
    pub fn json(kind: u32, value: &impl serde::Serialize) -> Result<Self> {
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
        let mut tls = if let Some(identity) = identity {
            let (certificate, key) = certificate(identity)?;
            builder
                .with_client_auth_cert(certificate, key)
                .map_err(|e| Error::Transport(e.to_string()))?
        } else {
            builder.with_no_client_auth()
        };
        tls.alpn_protocols.push(MAGIC.to_vec());
        let stream = TcpStream::connect(address)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        stream.set_nodelay(true)?;
        let stream = TlsConnector::from(Arc::new(tls))
            .connect(ServerName::IpAddress(address.ip().into()), stream)
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if stream.get_ref().1.alpn_protocol() != Some(MAGIC) {
            return Err(Error::Protocol);
        }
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
        let mut tls = builder
            .with_single_cert(certificate, key)
            .map_err(|e| Error::Transport(e.to_string()))?;
        tls.alpn_protocols.push(MAGIC.to_vec());
        Ok(Self {
            listener: TcpListener::bind(address)
                .await
                .map_err(|error| match error.kind() {
                    std::io::ErrorKind::AddrNotAvailable => {
                        Error::Unavailable("sharing_address_unavailable")
                    }
                    std::io::ErrorKind::AddrInUse => Error::Unavailable("remote_listen_failed"),
                    _ => error.into(),
                })?,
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
        if stream.get_ref().1.alpn_protocol() != Some(MAGIC) {
            return Err(Error::Protocol);
        }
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
    let header = header(message.kind, message.body.len())?;
    let started = crate::clock::millis();
    // Discard revoked queued work before writing its header. Once any part of
    // the frame is on the wire, interruption requires resetting the stream.
    if !allowed(message) {
        return Ok(());
    }
    for (index, chunk) in std::iter::once(header.as_slice())
        .chain(message.body.chunks(16384))
        .enumerate()
    {
        if index > 0 && !allowed(message) {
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
fn header(kind: u32, length: usize) -> Result<[u8; 12]> {
    validate(kind, length)?;
    let mut header = [0; 12];
    header[..4].copy_from_slice(MAGIC);
    header[4..8].copy_from_slice(&kind.to_be_bytes());
    header[8..12].copy_from_slice(&(length as u32).to_be_bytes());
    Ok(header)
}

// Credentials never enter a JSON value, a debug-printable Message or a queue.
pub(super) async fn send_access(connection: &mut Connection, secret: &[u8]) -> Result<()> {
    let header = header(ACCESS_PASSWORD, secret.len())?;
    tokio::time::timeout(Duration::from_secs(3), async {
        connection.stream.write_all(&header).await?;
        connection.stream.write_all(secret).await
    })
    .await
    .map_err(|_| Error::Unavailable("remote_transport_timeout"))??;
    Ok(())
}

pub(super) async fn read_access(
    connection: &mut Connection,
) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut header = [0; 12];
        connection.stream.read_exact(&mut header).await?;
        let (kind, length) = parse_header(&header)?;
        if kind != ACCESS_PASSWORD {
            return Err(Error::Protocol);
        }
        let mut secret = zeroize::Zeroizing::new(vec![0; length]);
        connection.stream.read_exact(&mut secret).await?;
        Ok(secret)
    })
    .await
    .map_err(|_| Error::Unavailable("remote_handshake_timeout"))?
}

fn parse_header(header: &[u8; 12]) -> Result<(u32, usize)> {
    if &header[..4] != MAGIC {
        return Err(Error::Protocol);
    }
    let kind = u32::from_be_bytes(header[4..8].try_into().expect("header"));
    let length = u32::from_be_bytes(header[8..12].try_into().expect("header")) as usize;
    validate(kind, length)?;
    Ok((kind, length))
}

pub async fn receive<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Message> {
    let mut header = [0; 12];
    reader.read_exact(&mut header[..1]).await?;
    tokio::time::timeout(Duration::from_secs(3), async {
        reader.read_exact(&mut header[1..]).await?;
        let (kind, length) = parse_header(&header)?;
        if kind == ACCESS_PASSWORD {
            return Err(Error::Protocol);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await?;
        Ok(Message { kind, body })
    })
    .await
    .map_err(|_| Error::Unavailable("remote_transport_timeout"))?
}
fn validate(kind: u32, length: usize) -> Result<()> {
    if !(HELLO..=ACCESS_PASSWORD).contains(&kind)
        || (kind == ACCESS_PASSWORD
            && !(1..=super::device::MAX_ACCESS_PASSWORD_BYTES).contains(&length))
        || (kind == PERMISSIONS && length != 4)
        || (kind == DECODER_READY && length != 1)
        || (matches!(kind, FILE_WRITE | FILE_DATA)
            && !(3..=2 + FILE_METADATA + super::files::CHUNK).contains(&length))
        || kind == CAPTURE_VIDEO
        || length > 65536
        || (kind == AUDIO && (!(4..=3840).contains(&length) || !length.is_multiple_of(4)))
        || (matches!(kind, KEYFRAME | CONSENT_PENDING | ACCESS_REQUEST) && length != 0)
        || (kind == FRAGMENT && !(9..=FRAGMENT_BYTES + 8).contains(&length))
    {
        return Err(Error::Invalid("remote_invalid_message"));
    }
    Ok(())
}
pub struct Channels {
    pub urgent: mpsc::Sender<Message>,
    pub files: mpsc::Sender<Message>,
    pub audio: mpsc::Sender<Message>,
    pub video: mpsc::Sender<Message>,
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
        let (files, mut file_rx) = mpsc::channel::<Message>(8);
        let (audio, mut audio_rx) = mpsc::channel::<Message>(3);
        let (video, video_rx) = mpsc::channel::<Message>(1);
        let mut pictures = Pictures {
            queue: video_rx,
            pending: None,
            fragment: Vec::new(),
        };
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
            let mut priority_burst = 0u8;
            loop {
                // Reserve service for bulk traffic even during continuous input.
                // Select independently between file blocks and picture fragments.
                let priority = priority_burst < 8 || (file_rx.is_empty() && pictures.is_empty());
                let (message, high_priority) = tokio::select! {
                    biased;
                    message = high.recv(), if priority => (message, true),
                    message = audio_rx.recv(), if priority => (message, true),
                    message = async {
                        tokio::select! {
                            message = file_rx.recv() => message,
                            message = pictures.next() => message,
                        }
                    } => (message, false),
                };
                priority_burst = if high_priority {
                    priority_burst.saturating_add(1)
                } else {
                    0
                };
                let Some(message) = message else { break };
                if let Err(error) = send_authorized(&mut writer, &message, allowed.as_ref()).await {
                    let _ = errors.send(Err(error)).await;
                    break;
                }
                if message.kind == CLOSE {
                    break;
                }
                pictures.recycle(message);
            }
        });
        Self {
            urgent,
            files,
            audio,
            video,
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
    /// Complete the final control frame while the caller's grant is still live.
    /// Revoking a partially written media frame must reset the stream instead.
    pub async fn close(&mut self, reason: Option<&str>) {
        let close = reason
            .and_then(|code| Message::json(CLOSE, &serde_json::json!({"error":code})).ok())
            .unwrap_or(Message {
                kind: CLOSE,
                body: vec![],
            });
        if self
            .urgent
            .send_timeout(close, Duration::from_millis(250))
            .await
            .is_ok()
            && let Some(writer) = self.tasks.last_mut()
            && tokio::time::timeout(Duration::from_millis(250), writer)
                .await
                .is_ok()
        {
            self.tasks.pop();
        }
    }
    pub async fn stop(self) {
        self.stop_with_reason(None).await;
    }
    pub async fn stop_with_reason(mut self, reason: Option<&str>) {
        self.close(reason).await;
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
/// Format changes share this FIFO with pictures and cannot overtake a partial frame.
struct Pictures {
    queue: mpsc::Receiver<Message>,
    pending: Option<(Vec<u8>, usize)>,
    fragment: Vec<u8>,
}

impl Pictures {
    fn is_empty(&self) -> bool {
        self.pending.is_none() && self.queue.is_empty()
    }

    async fn next(&mut self) -> Option<Message> {
        if self.pending.is_none() {
            let message = self.queue.recv().await?;
            if message.kind != CAPTURE_VIDEO {
                return Some(message);
            }
            self.pending = Some((message.body, 0));
        }
        let (bytes, offset) = self.pending.as_mut()?;
        let end = (*offset + FRAGMENT_BYTES).min(bytes.len());
        let mut body = std::mem::take(&mut self.fragment);
        body.clear();
        body.reserve(end - *offset + 8);
        body.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        body.extend_from_slice(&(*offset as u32).to_be_bytes());
        body.extend_from_slice(&bytes[*offset..end]);
        *offset = end;
        if end == bytes.len() {
            self.pending = None;
        }
        Some(Message {
            kind: FRAGMENT,
            body,
        })
    }

    fn recycle(&mut self, mut message: Message) {
        if message.kind == FRAGMENT {
            message.body.clear();
            self.fragment = message.body;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fragments_reuse_storage_and_keep_format_between_complete_pictures() {
        let (tx, queue) = mpsc::channel(3);
        let frames = [
            vec![1; FRAGMENT_BYTES * 5 + 17],
            vec![2; FRAGMENT_BYTES * 6 + 1],
        ];
        tx.try_send(Message {
            kind: CAPTURE_VIDEO,
            body: frames[0].clone(),
        })
        .unwrap();
        tx.try_send(Message {
            kind: ACCEPTED,
            body: b"format".to_vec(),
        })
        .unwrap();
        tx.try_send(Message {
            kind: CAPTURE_VIDEO,
            body: frames[1].clone(),
        })
        .unwrap();
        drop(tx);
        let mut pictures = Pictures {
            queue,
            pending: None,
            fragment: Vec::new(),
        };
        let mut decoder = Picture::default();
        let mut output = Vec::new();
        let mut storage = None;
        let mut format_seen = false;
        let mut encoded = Vec::new();
        while let Some(message) = pictures.next().await {
            send(&mut encoded, &message).await.unwrap();
            if message.kind == ACCEPTED {
                assert_eq!(output.len(), 1, "format cannot overtake fragments");
                format_seen = true;
            } else {
                validate(message.kind, message.body.len()).unwrap();
                if let Some(pointer) = storage {
                    assert_eq!(message.body.as_ptr(), pointer);
                } else {
                    storage = Some(message.body.as_ptr());
                }
                if let Some(frame) = decoder.accept(&message.body).unwrap() {
                    if !output.is_empty() {
                        assert!(format_seen);
                    }
                    output.push(frame);
                }
            }
            pictures.recycle(message);
        }
        assert!(pictures.is_empty());
        assert_eq!(output, frames);
        assert!(frames.iter().all(|frame| frame.len() > 65536));
        let mut reader = encoded.as_slice();
        let mut picture = Picture::default();
        let mut decoded = Vec::new();
        while !reader.is_empty() {
            let message = receive(&mut reader).await.unwrap();
            if message.kind == FRAGMENT
                && let Some(frame) = picture.accept(&message.body).unwrap()
            {
                decoded.push(frame);
            }
        }
        assert_eq!(decoded, frames);
    }

    #[tokio::test]
    async fn oversized_fragment_is_rejected_before_reading_its_body() {
        for (kind, length) in [
            (CONSENT_PENDING, 1),
            (ACCESS_REQUEST, 1),
            (ACCESS_PASSWORD, 0),
            (
                ACCESS_PASSWORD,
                super::super::device::MAX_ACCESS_PASSWORD_BYTES + 1,
            ),
            (FRAGMENT, FRAGMENT_BYTES + 9),
            (FILE_DATA, 3 + FILE_METADATA + super::super::files::CHUNK),
        ] {
            let mut header = Vec::from(MAGIC.as_slice());
            header.extend_from_slice(&kind.to_be_bytes());
            header.extend_from_slice(&(length as u32).to_be_bytes());
            assert!(matches!(
                receive(&mut header.as_slice()).await,
                Err(Error::Invalid("remote_invalid_message"))
            ));
        }
        let mut fragment = vec![0; 9];
        fragment[..4].copy_from_slice(&((MAX_PICTURE + 1) as u32).to_be_bytes());
        assert!(Picture::default().accept(&fragment).is_err());
    }
}
