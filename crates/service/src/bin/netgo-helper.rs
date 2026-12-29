//! Root-only, owner-checked local helper. The protocol exposes only owned network operations.
#[cfg(target_os = "linux")]
mod linux {
    use clap::Parser;
    use netgo_domain::{Error, NetworkPolicy, Result, ServerConfig};
    use netgo_service::{
        gateway::{HelperRequest, MAX_POLICY_BYTES, nft},
        operations,
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::{
            fs::{MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
        path::PathBuf,
        process::{Command, Stdio},
    };
    #[derive(Parser)]
    #[command(version)]
    struct Args {
        #[arg(long, default_value = "/etc/netgo/site.json")]
        config: PathBuf,
        #[arg(long)]
        allow_uid: Option<u32>,
    }
    fn run_nft(script: &str) -> Result<()> {
        let mut child = Command::new("nft")
            .args(["-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or(Error::Platform("nft input unavailable".into()))?
            .write_all(script.as_bytes())?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(Error::Platform(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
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
        let uid = args
            .allow_uid
            .unwrap_or(std::fs::metadata(&args.config)?.uid());
        let forward_path = "/proc/sys/net/ipv4/ip_forward";
        if std::fs::read_to_string(forward_path)?.trim() != "1" {
            std::fs::write(forward_path, "1\n")?;
        }
        if config.bypass.enabled {
            let gateway = &config.bypass.gateway;
            let table = "51820";
            let route = Command::new("ip")
                .args([
                    "route",
                    "replace",
                    "default",
                    "via",
                    gateway,
                    "dev",
                    &config.lan_interface,
                    "table",
                    table,
                ])
                .status()?;
            if !route.success() {
                return Err(Error::Platform("bypass_route_failed".into()));
            }
            let status = Command::new("ip").args(["rule", "show"]).output()?;
            if !String::from_utf8_lossy(&status.stdout).contains("51820") {
                let status = Command::new("ip")
                    .args([
                        "rule", "add", "priority", "18500", "fwmark", "51820", "lookup", table,
                    ])
                    .status()?;
                if !status.success() {
                    return Err(Error::Platform("bypass_rule_failed".into()));
                }
            }
        }
        let socket = &config.helper_socket;
        if socket.exists() {
            if UnixStream::connect(socket).is_ok() {
                return Err(Error::Invalid("helper_already_running"));
            }
            std::fs::remove_file(socket)?;
        }
        let listener = UnixListener::bind(socket)?;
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
        let result = supervisor.serve(listener, uid, seed);
        supervisor.stop();
        result
    }
    use netgo_network::Network;
    use std::time::{Duration, Instant};

    fn bypass_routes(config: &ServerConfig) -> Result<()> {
        if config.bypass.enabled {
            for (cidr, interface) in config
                .local_cidrs
                .iter()
                .map(|cidr| (cidr.to_string(), config.lan_interface.as_str()))
                .chain(std::iter::once((
                    config.overlay_cidr.to_string(),
                    config.interface.as_str(),
                )))
            {
                let status = Command::new("ip")
                    .args([
                        "route", "replace", &cidr, "dev", interface, "table", "51820",
                    ])
                    .status()?;
                if !status.success() {
                    return Err(Error::Platform("bypass_local_route_failed".into()));
                }
            }
        }

        Ok(())
    }

    struct Supervisor<'a> {
        config: &'a ServerConfig,
        network: Option<Network>,
        revision: u64,
        applied: bool,
        installed: Option<NetworkPolicy>,
        attempts: u32,
        retry_at: Instant,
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
            }
        }
        fn running(&self) -> bool {
            self.network.as_ref().is_some_and(Network::running)
        }
        fn clear(&mut self) -> Result<()> {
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
            if let Some(batch) = nft::update(self.config, &empty, None)? {
                run_nft(&batch)?;
            }
            reset.map(|_| ())
        }
        fn stop(&mut self) {
            if let Err(error) = self.clear() {
                eprintln!("gateway clear: {error}");
            }
            if let Some(mut network) = self.network.take()
                && let Err(error) = netgo_platform::runtime().block_on(network.stop())
            {
                eprintln!("gateway stop: {error}");
            }
        }
        fn start(&mut self, seed: [u8; 32]) -> Result<()> {
            self.clear()?;
            self.network =
                Some(netgo_platform::runtime().block_on(Network::gateway(seed, self.config))?);
            bypass_routes(self.config)
        }
        fn supervise(&mut self, seed: [u8; 32]) {
            if self.running() {
                return;
            }
            if self.network.is_some() {
                self.stop();
            }
            if Instant::now() < self.retry_at {
                return;
            }
            if let Err(error) = self.start(seed) {
                eprintln!("gateway restart: {error}");
                self.stop();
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
            let batch = nft::update(self.config, &policy, self.installed.as_ref())?;
            let network = self
                .network
                .as_mut()
                .ok_or(Error::Unavailable("gateway_recovering"))?;
            if let Some(script) = batch {
                run_nft(&script)?;
            }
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
                        self.stop();
                    }
                }),
                HelperRequest::Clear => self.clear().inspect_err(|_| self.stop()),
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
