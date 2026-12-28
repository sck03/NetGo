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
        Ok(format!(
            "flush table inet netgo\ntable inet netgo {{\nset leased4 {{ type ipv4_addr; flags timeout; elements = {{ {} }}; }}\nchain forward {{ type filter hook forward priority -10; policy accept;\niifname \"{}\" ip saddr != @leased4 drop\niifname \"{}\" ct state established,related accept\n{}\niifname \"{}\" drop\n}}\nchain nat {{ type nat hook postrouting priority srcnat; policy accept; ip saddr {} oifname \"{}\" masquerade; }}\n{bypass}\n}}\n",
            members.join(", "),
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
        let status = Command::new("nft")
            .args(["list", "table", "inet", "netgo"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            run_nft("add table inet netgo\n")?;
        }
        let runtime = netgo_platform::runtime();
        let seed: [u8; 32] = std::fs::read(
            args.config
                .parent()
                .ok_or(Error::Invalid("invalid_config_path"))?
                .join("gateway.seed"),
        )?
        .try_into()
        .map_err(|_| Error::Invalid("invalid_gateway_key"))?;
        let mut network = runtime.block_on(netgo_network::Network::gateway(seed, &config))?;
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
        let mut revision = 0u64;
        let mut applied = false;
        for incoming in listener.incoming() {
            let Ok(mut stream) = incoming else { continue };
            if credential(&stream).ok() != Some(uid) {
                continue;
            }
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
            stream.set_write_timeout(Some(std::time::Duration::from_secs(3)))?;
            let result = (|| -> Result<()> {
                let mut line = String::new();
                BufReader::new(stream.try_clone()?)
                    .take(1_048_577)
                    .read_line(&mut line)?;
                if line.len() > 1_048_576 || !line.ends_with('\n') {
                    return Err(Error::Invalid("invalid_helper_message"));
                }
                let request: serde_json::Value = serde_json::from_str(&line)?;
                match request["operation"].as_str() {
                    Some("apply") => {
                        let policy: NetworkPolicy =
                            serde_json::from_value(request["policy"].clone())?;
                        if policy.revision < revision {
                            return Err(Error::Conflict);
                        }
                        applied = false;
                        run_nft(&render(&config, &policy)?)?;
                        network.gateway_policy(&policy, &config.site.gateway_ip)?;
                        revision = policy.revision;
                        applied = true;
                        Ok(())
                    }
                    Some("clear") => {
                        applied = false;
                        let policy = NetworkPolicy {
                            revision,
                            leases: vec![],
                            remote_routes: vec![],
                            peers: vec![],
                        };
                        run_nft(&render(&config, &policy)?)?;
                        network.gateway_policy(&policy, &config.site.gateway_ip)?;
                        Ok(())
                    }
                    Some("status") => Ok(()),
                    _ => Err(Error::Invalid("invalid_helper_operation")),
                }
            })();
            let reply = match result {
                Ok(()) => {
                    serde_json::json!({"ok":true,"revision":revision,"applied":applied && network.running()})
                }
                Err(error) => serde_json::json!({"ok":false,"error":error.to_string()}),
            };
            let _ = stream.write_all(serde_json::to_string(&reply)?.as_bytes());
            let _ = stream.write_all(b"\n");
        }
        Ok(())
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
