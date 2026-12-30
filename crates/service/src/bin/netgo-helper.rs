//! Root-only, owner-checked local helper. The protocol exposes only owned network operations.
#[cfg(target_os = "linux")]
mod linux {
    use clap::Parser;
    use netgo_domain::{Error, NetworkPolicy, Result, ServerConfig};
    use netgo_service::{
        gateway::{HelperRequest, MAX_POLICY_BYTES, lifecycle},
        operations,
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
        path::PathBuf,
    };
    #[derive(Parser)]
    #[command(version)]
    struct Args {
        #[arg(long, default_value = "/etc/netgo/site.json")]
        config: PathBuf,
        /// Override the netgo service account for a custom deployment.
        #[arg(long)]
        allow_uid: Option<u32>,
        /// Remove only this site's owned gateway objects; requires a stopped helper.
        #[arg(long)]
        cleanup: bool,
    }
    static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    extern "C" fn terminate(_: libc::c_int) {
        STOP.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    fn install_signals() -> Result<()> {
        // SAFETY: sigaction is initialized and its handler only stores to a
        // lock-free atomic. No allocation, IO, or cleanup runs in signal context.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = terminate as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            for signal in [libc::SIGTERM, libc::SIGINT] {
                if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
        }
        Ok(())
    }
    fn credential(stream: &UnixStream) -> Result<u32> {
        use std::os::fd::AsRawFd;
        let mut credential = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: the socket and writable ucred buffer are valid for getsockopt's exact size.
        if unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut credential as *mut libc::ucred).cast(),
                &mut size,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(credential.uid)
    }
    pub fn main() -> Result<()> {
        let args = Args::parse();
        if unsafe { libc::geteuid() } != 0 {
            return Err(Error::Forbidden);
        }
        let config = operations::load(&args.config)?;
        let uid = match args.allow_uid {
            Some(uid) => uid,
            None => lifecycle::helper_uid()?,
        };
        if args.cleanup {
            return lifecycle::cleanup(&config, uid);
        }
        let _lock = lifecycle::GatewayLock::acquire()?;
        install_signals()?;
        let socket = &config.helper_socket;
        lifecycle::remove_stale_socket(socket, uid)?;
        let listener = UnixListener::bind(socket)?;
        let result = (|| {
            std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
            use std::os::unix::ffi::OsStrExt;
            let path = std::ffi::CString::new(socket.as_os_str().as_bytes())
                .map_err(|_| Error::Invalid("invalid_socket_path"))?;
            if unsafe { libc::chown(path.as_ptr(), uid, uid) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let seed: [u8; 32] = std::fs::read(
                args.config
                    .parent()
                    .ok_or(Error::Invalid("invalid_config_path"))?
                    .join("gateway.seed"),
            )?
            .try_into()
            .map_err(|_| Error::Invalid("invalid_gateway_key"))?;
            let mut supervisor = Supervisor::new(&config);
            let result = supervisor
                .start(seed)
                .and_then(|()| supervisor.serve(listener, uid, seed));
            let stopped = supervisor
                .stop()
                .inspect_err(|error| eprintln!("gateway cleanup: {error:?}"));
            result.and(stopped)
        })();
        let removed = std::fs::remove_file(socket).map_err(Error::from);
        result.and(removed)
    }
    use netgo_network::Network;
    use std::time::{Duration, Instant};

    struct Supervisor<'a> {
        config: &'a ServerConfig,
        network: Option<Network>,
        revision: u64,
        applied: bool,
        installed: Option<NetworkPolicy>,
        attempts: u32,
        retry_at: Instant,
        owned: bool,
    }
    impl<'a> Supervisor<'a> {
        fn new(config: &'a ServerConfig) -> Self {
            Self {
                config,
                network: None,
                revision: 0,
                applied: false,
                installed: None,
                attempts: 0,
                retry_at: Instant::now(),
                owned: false,
            }
        }
        fn running(&self) -> bool {
            self.network.as_ref().is_some_and(Network::running)
        }
        fn clear(&mut self) -> Result<()> {
            if !self.owned {
                return Err(Error::Unavailable("gateway_recovering"));
            }
            self.applied = false;
            self.installed = None;
            let empty = NetworkPolicy {
                revision: self.revision,
                ..NetworkPolicy::default()
            };
            let reset = self
                .network
                .as_mut()
                .map(|n| n.gateway_policy(&empty, &self.config.site.gateway_ip))
                .transpose();
            lifecycle::apply(self.config, &empty, None)?;
            reset.map(|_| ())
        }
        fn stop(&mut self) -> Result<()> {
            let mut failure = None;
            if self.owned
                && let Err(error) = self.clear()
            {
                failure = Some(error);
            }
            if let Some(mut network) = self.network.take()
                && let Err(error) = netgo_platform::runtime().block_on(network.stop())
            {
                failure.get_or_insert(error);
            }
            if self.owned {
                match lifecycle::teardown(self.config) {
                    Ok(()) => self.owned = false,
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
            failure.map_or(Ok(()), Err)
        }
        fn start(&mut self, seed: [u8; 32]) -> Result<()> {
            lifecycle::prepare(self.config)?;
            self.owned = true;
            self.network =
                Some(netgo_platform::runtime().block_on(Network::gateway(seed, self.config))?);
            lifecycle::setup_routes(self.config)
        }
        fn supervise(&mut self, seed: [u8; 32]) {
            if self.running() {
                return;
            }
            if self.network.is_some() || self.owned {
                if let Err(error) = self.stop() {
                    eprintln!("gateway cleanup: {error:?}");
                    return;
                }
            }
            if Instant::now() < self.retry_at {
                return;
            }
            if let Err(error) = self.start(seed) {
                eprintln!("gateway restart: {error:?}");
                if let Err(error) = self.stop() {
                    eprintln!("gateway rollback: {error:?}");
                }
            }
            // Repeated early exits also back off. Only successful policy
            // delivery resets the retry window.
            self.retry_at = Instant::now() + Duration::from_secs(1 << self.attempts.min(5));
            self.attempts = self.attempts.saturating_add(1);
        }
        fn apply(&mut self, mut policy: NetworkPolicy) -> Result<()> {
            if policy.revision < self.revision {
                return Err(Error::Conflict);
            }
            if !self.running() {
                return Err(Error::Unavailable("gateway_recovering"));
            }
            self.applied = false;
            lifecycle::apply(self.config, &policy, self.installed.as_ref())?;
            let network = self
                .network
                .as_mut()
                .ok_or(Error::Unavailable("gateway_recovering"))?;
            network.gateway_policy(&policy, &self.config.site.gateway_ip)?;
            if !network.running() {
                return Err(Error::Unavailable("gateway_recovering"));
            }
            self.revision = policy.revision;
            policy.peers = Vec::new();
            self.installed = Some(policy);
            self.applied = true;
            self.attempts = 0;
            Ok(())
        }
        fn request(&mut self, stream: &UnixStream) -> Result<()> {
            let mut line = String::new();
            BufReader::new(stream)
                .take(MAX_POLICY_BYTES as u64 + 1)
                .read_line(&mut line)?;
            if line.len() > MAX_POLICY_BYTES || !line.ends_with('\n') {
                return Err(Error::Invalid("invalid_helper_message"));
            }
            match serde_json::from_str::<HelperRequest>(&line)? {
                HelperRequest::Apply { policy } => self.apply(*policy).inspect_err(|_| {
                    if !self.applied && self.clear().is_err() {
                        if let Err(error) = self.stop() {
                            eprintln!("gateway stop: {error:?}");
                        }
                    }
                }),
                HelperRequest::Clear => self.clear().inspect_err(|_| {
                    if let Err(error) = self.stop() {
                        eprintln!("gateway stop: {error:?}");
                    }
                }),
                HelperRequest::Status => Ok(()),
            }
        }
        fn serve(&mut self, listener: UnixListener, uid: u32, seed: [u8; 32]) -> Result<()> {
            use std::os::fd::AsRawFd;
            let mut poll = libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            listener.set_nonblocking(true)?;
            loop {
                if STOP.load(std::sync::atomic::Ordering::Relaxed) {
                    return Ok(());
                }
                self.supervise(seed);
                // SAFETY: poll points to one live descriptor for this whole call.
                let ready = unsafe { libc::poll(&mut poll, 1, 500) };
                if ready < 0 {
                    let error = std::io::Error::last_os_error();
                    if error.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error.into());
                }
                if ready == 0 {
                    continue;
                }
                if poll.revents & libc::POLLIN == 0 {
                    return Err(Error::Unavailable("helper_listener_failed"));
                }
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                if credential(&stream).ok() != Some(uid)
                    || stream.set_nonblocking(false).is_err()
                    || stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .is_err()
                    || stream
                        .set_write_timeout(Some(Duration::from_secs(3)))
                        .is_err()
                {
                    continue;
                }
                let reply = match self.request(&stream) {
                    Ok(()) => {
                        let running = self.running();
                        serde_json::json!({"ok":true,"revision":self.revision,"applied":self.applied && running,
                        "running":running,"recovering":!running,"restart_attempts":self.attempts})
                    }
                    Err(error) => serde_json::json!({"ok":false,"error":error.to_string()}),
                };
                let _ = writeln!(stream, "{reply}");
            }
        }
    }
}
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux::main().map_err(Into::into)
}
#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("netgo-helper requires Linux".into())
}
