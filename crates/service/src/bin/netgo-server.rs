use clap::Parser;
use netgo_service::{http, operations};
use rustls::pki_types::pem::PemObject;
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

#[derive(Parser)]
#[command(version, about = "NetGo Rust control server")]
struct Args {
    #[arg(long, default_value = "/etc/netgo/site.json")]
    config: PathBuf,
}
struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    handshakes: tokio::task::JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}
impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                completed = self.handshakes.join_next(), if !self.handshakes.is_empty() => match completed {
                    Some(Ok(Some(connection)))=>return connection,
                    Some(Err(error))=>tracing::warn!(%error,"TLS worker stopped"),
                    _=>{}
                },
                accepted = self.listener.accept(), if self.handshakes.len()<64 => match accepted {
                    Ok((stream,address))=>{
                        let acceptor=self.acceptor.clone();
                        self.handshakes.spawn(async move{
                            match tokio::time::timeout(std::time::Duration::from_secs(5),acceptor.accept(stream)).await{
                                Ok(Ok(stream))=>Some((stream,address)),
                                _=>{tracing::debug!(%address,"TLS handshake rejected");None}
                            }
                        });
                    }
                    Err(error)=>{
                        tracing::warn!(%error,"listener accept failed");
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                },
            }
        }
    }
    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "netgo=info".into()),
        )
        .json()
        .init();
    let args = Args::parse();
    let config = operations::load(&args.config)?;
    let service = operations::service(config.clone())?;
    let certificate = rustls::pki_types::CertificateDer::pem_file_iter(&config.tls_certificate)?
        .collect::<Result<Vec<_>, _>>()?;
    let key = rustls::pki_types::PrivateKeyDer::from_pem_file(&config.tls_key)?;
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(certificate, key)?;
    let listener = TlsListener {
        listener: TcpListener::bind(config.listen).await?,
        acceptor: TlsAcceptor::from(Arc::new(tls)),
        handshakes: tokio::task::JoinSet::new(),
    };
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    let cleanup = service.clone();
    let task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {_=stopped.changed()=>break,_=ticker.tick()=>{
                let cleanup=cleanup.clone();if let Ok(Err(error))=tokio::task::spawn_blocking(move||cleanup.sweep()).await {tracing::warn!(%error,"expiry sweep failed");}
            }}
        }
    });
    tracing::info!(address=%config.listen,"NetGo Rust server started");
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let shutdown = async move {
        #[cfg(unix)]
        tokio::select! { _=tokio::signal::ctrl_c()=>{}, _=terminate.recv()=>{} }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
        let _ = stop.send(true);
    };
    axum::serve(listener, http::router(service.clone()))
        .with_graceful_shutdown(shutdown)
        .await?;
    task.await?;
    let _ = service.gate.fail_closed();
    Ok(())
}
