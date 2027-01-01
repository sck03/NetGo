use clap::Parser;
use netgo_service::{certificates::TlsIdentity, http, operations};
use std::{future::IntoFuture, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

#[derive(Parser)]
#[command(version, about = "NetGo Rust control server")]
struct Args {
    #[arg(long, default_value = "/etc/netgo/site.json")]
    config: PathBuf,
}

fn report_uplink(status: &str) {
    tracing::info!(status, "site uplink");
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("NOTIFY_SOCKET") {
        use std::os::{
            linux::net::SocketAddrExt,
            unix::{
                ffi::OsStrExt,
                net::{SocketAddr, UnixDatagram},
            },
        };
        let address = match path.as_bytes().strip_prefix(b"@") {
            Some(name) => SocketAddr::from_abstract_name(name),
            None => SocketAddr::from_pathname(path),
        };
        // Status reporting must never delay the relay or a shutdown.
        if let (Ok(socket), Ok(address)) = (UnixDatagram::unbound(), address)
            && socket.set_nonblocking(true).is_ok()
        {
            let _ = socket.send_to_addr(format!("STATUS={status}").as_bytes(), &address);
        }
    }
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
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run());
    // Blocking OS/database work cannot be aborted by dropping an async task.
    runtime.shutdown_timeout(Duration::from_secs(3));
    result
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "netgo=info".into()),
        )
        .json()
        .init();
    let args = Args::parse();
    let config = operations::load(&args.config)?;
    let link = netgo_service::relay::SiteLink::load(&args.config, &config)?;
    let service = operations::service(config.clone())?;
    let tls = TlsIdentity::load(&config.tls_certificate, &config.tls_key)?.server()?;
    let listener = TlsListener {
        listener: TcpListener::bind(config.listen).await?,
        acceptor: TlsAcceptor::from(Arc::new(tls)),
        handshakes: tokio::task::JoinSet::new(),
    };
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    let final_stop = stop.clone();
    let mut draining = stop.subscribe();
    let mut link_stop = stop.subscribe();
    let uplink = tokio::spawn(async move {
        if let Some(link) = link {
            tokio::select! {_=link_stop.changed()=>{}, _=link.run(report_uplink)=>{}}
        } else {
            report_uplink("未配置中继");
        }
    });
    let cleanup = service.clone();
    let task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = stopped.changed() => break,
                _ = ticker.tick() => {}
            }
            let cleanup = cleanup.clone();
            match tokio::task::spawn_blocking(move || cleanup.sweep()).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "expiry sweep failed"),
                Err(error) => tracing::error!(%error, "expiry worker failed"),
            }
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
    let server = axum::serve(listener, http::router(service.clone()))
        .with_graceful_shutdown(shutdown)
        .into_future();
    tokio::pin!(server);
    let result = tokio::select! {
        result = &mut server => result,
        _ = draining.changed() => match tokio::time::timeout(Duration::from_secs(10), &mut server).await {
            Ok(result) => result,
            Err(_) => { tracing::warn!("HTTP shutdown drain timed out"); Ok(()) }
        }
    };
    let _ = final_stop.send(true);
    tokio::join!(finish(uplink, "uplink"), finish(task, "expiry sweep"));
    let gate = service.gate.clone();
    let closed = tokio::task::spawn_blocking(move || gate.fail_closed());
    match tokio::time::timeout(Duration::from_secs(3), closed).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(error))) => tracing::warn!(%error, "gateway shutdown failed"),
        Ok(Err(error)) => tracing::warn!(%error, "gateway shutdown worker stopped"),
        Err(_) => tracing::warn!("gateway shutdown timed out"),
    }
    result?;
    Ok(())
}

async fn finish(mut task: tokio::task::JoinHandle<()>, name: &str) {
    match tokio::time::timeout(Duration::from_secs(3), &mut task).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, task=name, "background task stopped"),
        Err(_) => {
            tracing::warn!(task = name, "background shutdown timed out");
            task.abort();
        }
    }
}
