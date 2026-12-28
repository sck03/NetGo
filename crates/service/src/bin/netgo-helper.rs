//! Root-only, owner-checked local helper. The protocol exposes only owned network operations.
#[cfg(target_os = "linux")]
mod linux {
    use clap::Parser;
    use netgo_domain::{Error, NetworkPolicy, Result, ServerConfig, now};
    use netgo_service::operations;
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
    fn render(config: &ServerConfig, policy: &NetworkPolicy) -> Result<String> {
        if policy.leases.len() > 4096 || policy.remote_routes.len() > 4096 {
            return Err(Error::Capacity("gateway_capacity_exceeded"));
        }
        let mut members = Vec::new();
        let mut rules = Vec::new();
        let mut internet = Vec::new();
        for lease in &policy.leases {
            let ip: std::net::Ipv4Addr = lease
                .ip
                .parse()
                .map_err(|_| Error::Invalid("invalid_lease_ip"))?;
            if !config.overlay_cidr.contains(&ip) {
                return Err(Error::Invalid("lease_outside_overlay"));
            }
            let seconds = (lease.expires_at - now()).num_seconds();
            if seconds <= 0 {
                continue;
            }
            members.push(format!("{ip} timeout {}s", seconds.min(120)));
            for resource in &lease.resources {
                config.validate_resource(resource)?;
                if !resource.enabled {
                    continue;
                }
                if resource.protocol == "internet" {
                    internet.push(ip);
                    rules.push(format!(
                        "iifname \"{}\" ip saddr {ip} accept",
                        config.interface
                    ));
                    continue;
                }
                let protocol = match resource.protocol.as_str() {
                    "tcp" | "udp" => format!(
                        "{} dport {{ {} }}",
                        resource.protocol,
                        resource
                            .ports
                            .iter()
                            .map(u16::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    "icmp" => "ip protocol icmp".into(),
                    _ => return Err(Error::Invalid("invalid_resource_protocol")),
                };
                rules.push(format!(
                    "iifname \"{}\" ip saddr {ip} ip daddr {} {protocol} accept",
                    config.interface, resource.cidr
                ));
            }
        }
        for remote in &policy.remote_routes {
            let controller: std::net::Ipv4Addr = remote
                .controller_ip
                .parse()
                .map_err(|_| Error::Invalid("invalid_remote_route"))?;
            let host: std::net::Ipv4Addr = remote
                .host_ip
                .parse()
                .map_err(|_| Error::Invalid("invalid_remote_route"))?;
            if !config.overlay_cidr.contains(&controller)
                || !config.overlay_cidr.contains(&host)
                || remote.port < 1024
            {
                return Err(Error::Invalid("invalid_remote_route"));
            }
            rules.push(format!(
                "iifname \"{}\" ip saddr {controller} ip daddr {host} tcp dport {} accept",
                config.interface, remote.port
            ));
        }
        let bypass = if config.bypass.enabled && !internet.is_empty() {
            format!(
                "chain mark {{ type filter hook prerouting priority mangle; policy accept; iifname \"{}\" ip saddr {{ {} }} meta mark set 51820; }}",
                config.interface,
                internet
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        // Replace the owned table atomically, including named sets. A table
        // flush alone can leave old timeout elements in the leased set.
        let elements = if members.is_empty() {
            String::new()
        } else {
            format!("elements = {{ {} }};", members.join(", "))
        };
        Ok(format!(
            "add table inet netgo\ndelete table inet netgo\ntable inet netgo {{\nset leased4 {{ type ipv4_addr; flags timeout; {elements} }}\nchain forward {{ type filter hook forward priority -10; policy accept;\niifname \"{}\" ip saddr != @leased4 drop\niifname \"{}\" ct state established,related accept\n{}\niifname \"{}\" drop\n}}\nchain nat {{ type nat hook postrouting priority srcnat; policy accept; ip saddr {} oifname \"{}\" masquerade; }}\n{bypass}\n}}\n",
            config.interface,
            config.interface,
            rules.join("\n"),
            config.interface,
            config.overlay_cidr,
            config.lan_interface
        ))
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
                attempts: 0,
                retry_at: Instant::now(),
            }
        }
        fn running(&self) -> bool {
            self.network.as_ref().is_some_and(Network::running)
        }
        fn clear(&mut self) -> Result<()> {
            self.applied = false;
            let empty = NetworkPolicy {
                revision: self.revision,
                leases: vec![],
                remote_routes: vec![],
                peers: vec![],
            };
            let reset = self
                .network
                .as_mut()
                .map(|n| n.gateway_policy(&empty, &self.config.site.gateway_ip))
                .transpose();
            run_nft(&render(self.config, &empty)?)?;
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
        fn apply(&mut self, policy: NetworkPolicy) -> Result<()> {
            if policy.revision < self.revision {
                return Err(Error::Conflict);
            }
            if !self.running() {
                return Err(Error::Unavailable("gateway_recovering"));
            }
            self.applied = false;
            let script = render(self.config, &policy)?;
            let network = self
                .network
                .as_mut()
                .ok_or(Error::Unavailable("gateway_recovering"))?;
            run_nft(&script)?;
            network.gateway_policy(&policy, &self.config.site.gateway_ip)?;
            if !network.running() {
                return Err(Error::Unavailable("gateway_recovering"));
            }
            self.revision = policy.revision;
            self.applied = true;
            self.attempts = 0;
            Ok(())
        }
        fn request(&mut self, stream: &UnixStream) -> Result<()> {
            let mut line = String::new();
            BufReader::new(stream)
                .take(1_048_577)
                .read_line(&mut line)?;
            if line.len() > 1_048_576 || !line.ends_with('\n') {
                return Err(Error::Invalid("invalid_helper_message"));
            }
            let mut request: serde_json::Value = serde_json::from_str(&line)?;
            match request["operation"].as_str() {
                Some("apply") => {
                    let policy = serde_json::from_value(request["policy"].take())?;
                    self.apply(policy).inspect_err(|_| {
                        if !self.applied && self.clear().is_err() {
                            self.stop();
                        }
                    })
                }
                Some("clear") => self.clear().inspect_err(|_| self.stop()),
                Some("status") => Ok(()),
                _ => Err(Error::Invalid("invalid_helper_operation")),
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
