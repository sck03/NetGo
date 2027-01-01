//! Owned installation, backups and VPS pairing. Existing data is preserved by default.
use crate::{operations, relay::RelayConfig};
use netgo_domain::{crypto, *};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
mod archive;
mod systemd;
pub use archive::{VPS, backup, import_vps, restore};
pub use systemd::service;
fn archive_error(error: impl std::fmt::Display) -> Error {
    Error::Platform(error.to_string())
}
pub fn write_config(path: &Path, config: &ServerConfig) -> Result<()> {
    config.validate()?;
    netgo_platform::vault::atomic_write(path, &serde_json::to_vec_pretty(config)?)
}
pub fn pair(
    config_path: &Path,
    host: std::net::IpAddr,
    shared443: bool,
    output: &Path,
) -> Result<()> {
    if output.exists() {
        return Err(Error::Invalid("pairing_target_exists"));
    }
    let mut config = operations::load(config_path)?;
    let port = if shared443 { 443 } else { 28443 };
    let relay_address = std::net::SocketAddr::new(host, port);
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec![host.to_string()]).map_err(archive_error)?;
    let certificate = cert.pem();
    let client = crate::relay::SiteIdentity::generate()?;
    let signing = operations::signing_key(&config.signing_key)?;
    let site_key = crypto::encode(signing.verifying_key().as_bytes());
    let relay = RelayConfig {
        listen: std::net::SocketAddr::new(host, port),
        stun: std::net::SocketAddr::new(host, netgo_domain::RELAY_STUN_PORT),
        client_certificate: client.certificate.clone(),
        certificate: "/etc/netgo-vps/tls.crt".into(),
        key: "/etc/netgo-vps/tls.key".into(),
        site_id: config.site.id.clone(),
        site_key,
    };
    config.site.bump_revision()?;
    config
        .site
        .candidates
        .retain(|candidate| candidate.kind != "auxiliary");
    config.site.candidates.push(Candidate {
        id: "vps".into(),
        address: std::net::SocketAddr::new(host, if shared443 { 443 } else { 24443 }).to_string(),
        kind: "auxiliary".into(),
        stun_port: relay.stun.port(),
    });
    config.site.relays = vec![RelayEndpoint {
        address: relay_address,
        ca: certificate.clone(),
    }];
    config.validate()?;
    let parent = config_path
        .parent()
        .ok_or(Error::Invalid("invalid_configuration_path"))?;
    archive::pairing(
        output,
        [
            ("relay.json", serde_json::to_vec_pretty(&relay)?),
            ("tls.crt", certificate.into_bytes()),
            ("tls.key", signing_key.serialize_pem().into_bytes()),
        ],
    )?;
    operations::private_write(
        &parent.join(crate::relay::IDENTITY),
        &serde_json::to_vec(&client)?,
    )?;
    write_config(config_path, &config)
}
#[cfg(target_os = "linux")]
fn checked(command: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(command).args(args).status()?;
    if !status.success() {
        return Err(Error::Platform(format!(
            "{command} {} failed ({status})",
            args.join(" ")
        )));
    }
    Ok(())
}
pub fn install(source: &Path, vps: bool, plan: bool) -> Result<serde_json::Value> {
    let destination = PathBuf::from(if vps { "/opt/netgo-vps" } else { "/opt/netgo" });
    let config = if vps { "/etc/netgo-vps" } else { "/etc/netgo" };
    let binaries = if vps {
        vec!["netgo-relay", "netgoctl"]
    } else {
        vec![
            "netgo-server",
            "netgo-helper",
            "netgoctl",
            "netgo-ddns",
            "netgo-dns-hook",
        ]
    };
    let services: &[&str] = if vps {
        &["netgo-relay"]
    } else {
        &["netgo-helper", "netgo-server", "netgo-ddns"]
    };
    let value = serde_json::json!({"source":source,"destination":destination,"configuration":config,"binaries":binaries,"services":services});
    if plan {
        return Ok(value);
    }
    #[cfg(not(target_os = "linux"))]
    return Err(Error::Invalid("linux_installation_required"));
    #[cfg(target_os = "linux")]
    {
        if unsafe { libc::geteuid() } != 0 {
            return Err(Error::Forbidden);
        }
        if binaries.iter().any(|binary| !source.join(binary).is_file()) {
            return Err(Error::Invalid("incomplete_server_package"));
        }
        std::fs::create_dir_all(&destination)?;
        std::fs::create_dir_all(config)?;
        for binary in binaries {
            let input = source.join(binary);
            if !input.is_file() {
                return Err(Error::Invalid("incomplete_server_package"));
            }
            let temporary = destination.join(format!(".{binary}.new"));
            std::fs::copy(input, &temporary)?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755))?;
            std::fs::rename(temporary, destination.join(binary))?;
        }
        if !Command::new("id")
            .args(["-u", "netgo"])
            .stdout(std::process::Stdio::null())
            .status()?
            .success()
        {
            checked(
                "useradd",
                &[
                    "--system",
                    "--user-group",
                    "--home-dir",
                    "/var/lib/netgo",
                    "--shell",
                    "/usr/sbin/nologin",
                    "netgo",
                ],
            )?;
        }
        crate::gateway::lifecycle::helper_uid()?;
        let data = if vps {
            "/var/lib/netgo-vps"
        } else {
            "/var/lib/netgo"
        };
        std::fs::create_dir_all(data)?;
        checked("chown", &["netgo:netgo", data])?;
        checked("chmod", &["750", data])?;
        prepare_config(Path::new(config))?;
        let units = if vps {
            vec![(
                "netgo-relay",
                format!(
                    "{}/netgo-relay --config {config}/relay.json",
                    destination.display()
                ),
            )]
        } else {
            vec![
                (
                    "netgo-helper",
                    format!(
                        "{}/netgo-helper --config {config}/site.json",
                        destination.display()
                    ),
                ),
                (
                    "netgo-server",
                    format!(
                        "{}/netgo-server --config {config}/site.json",
                        destination.display()
                    ),
                ),
                (
                    "netgo-ddns",
                    format!(
                        "{}/netgo-ddns --config {config}/ddns.json",
                        destination.display()
                    ),
                ),
            ]
        };
        for (name, command) in units {
            let helper = name == "netgo-helper";
            let condition = if name == "netgo-ddns" {
                format!("ConditionPathExists={config}/ddns.json\n")
            } else {
                String::new()
            };
            let dependencies = if name == "netgo-server" {
                "Requires=netgo-helper.service\nAfter=netgo-helper.service\n"
            } else {
                ""
            };
            let privileges = if helper {
                "User=root\nGroup=netgo\nRuntimeDirectory=netgo\nRuntimeDirectoryMode=0750\nRuntimeDirectoryPreserve=yes\nTimeoutStopSec=30\nCapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_CHOWN CAP_DAC_READ_SEARCH\n"
            } else {
                "User=netgo\nGroup=netgo\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nProtectSystem=strict\nProtectHome=true\nPrivateTmp=true\n"
            };
            let notify = if name == "netgo-server" {
                "NotifyAccess=main\n"
            } else {
                ""
            };
            let unit = format!(
                "[Unit]\nDescription=NetGo Rust {name}\nAfter=network-online.target\nWants=network-online.target\n{condition}{dependencies}[Service]\n{privileges}{notify}ExecStart={command}\nRestart=on-failure\nRestartSec=3\nNoNewPrivileges=true\nUMask=0027\nReadWritePaths={data}\n[Install]\nWantedBy=multi-user.target\n"
            );
            operations::private_write(
                &PathBuf::from(format!("/etc/systemd/system/{name}.service")),
                unit.as_bytes(),
            )?;
        }
        if !vps {
            let service = format!(
                "[Unit]\nDescription=NetGo ACME renewal\nConditionPathExists={config}/acme-renewal.json\n[Service]\nType=oneshot\nExecStart={}/netgoctl acme-renew\n",
                destination.display()
            );
            operations::private_write(
                Path::new("/etc/systemd/system/netgo-acme.service"),
                service.as_bytes(),
            )?;
            operations::private_write(
                Path::new("/etc/systemd/system/netgo-acme.timer"),
                b"[Unit]\nDescription=NetGo certificate maintenance\n[Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n[Install]\nWantedBy=timers.target\n",
            )?;
        }
        checked("systemctl", &["daemon-reload"])?;
        if !vps {
            checked("systemctl", &["enable", "--now", "netgo-acme.timer"])?;
        }
        let link = if vps {
            "/usr/local/bin/ngv"
        } else {
            "/usr/local/bin/ng"
        };
        if !Path::new(link).exists() {
            std::os::unix::fs::symlink(destination.join("netgoctl"), link)?;
        }
        Ok(value)
    }
}
#[cfg(target_os = "linux")]
fn prepare_config(root: &Path) -> Result<()> {
    if root.is_symlink() {
        return Err(Error::Invalid("invalid_configuration_path"));
    }
    let permissions = |path: &Path, mode: &str| {
        let name = path
            .to_str()
            .ok_or(Error::Invalid("invalid_configuration_path"))?;
        checked("chgrp", &["netgo", name])?;
        checked("chmod", &[mode, name])
    };
    permissions(root, "750")?;
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            permissions(&entry.path(), "640")?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn prepare_service(vps: bool) -> Result<()> {
    let root = Path::new(if vps { "/etc/netgo-vps" } else { "/etc/netgo" });
    let path = root.join(if vps { "relay.json" } else { "site.json" });
    if !path.is_file() || path.is_symlink() || root.is_symlink() {
        return Err(Error::Invalid("service_not_configured"));
    }
    let privileged = unsafe { libc::geteuid() } == 0;
    if privileged {
        prepare_config(root)?;
    }
    if vps {
        return Ok(());
    }

    let database = operations::load(&path)?.database;
    // Only the installed unit's ReadWritePaths is managed by netgoctl.
    let data = Path::new("/var/lib/netgo");
    if database.parent() != Some(data) || data.is_symlink() || database.is_symlink() {
        return Err(Error::Invalid("invalid_database_path"));
    }
    if !database.is_file() || !netgo_store::Sqlite::has_users(&database)? {
        return Err(Error::Platform(
            "尚未创建管理员，请运行 sudo ng 并选择 1 完成首次配置".into(),
        ));
    }
    if privileged {
        let name = database
            .to_str()
            .ok_or(Error::Invalid("invalid_database_path"))?;
        for file in [
            name.to_owned(),
            format!("{name}-wal"),
            format!("{name}-shm"),
        ] {
            let path = Path::new(&file);
            if path.is_file() && !path.is_symlink() {
                checked("chown", &["netgo:netgo", &file])?;
                checked("chmod", &["600", &file])?;
            }
        }
    }
    Ok(())
}
pub fn uninstall(vps: bool, purge: bool, plan: bool) -> Result<serde_json::Value> {
    let root = if vps { "/opt/netgo-vps" } else { "/opt/netgo" };
    let config = if vps { "/etc/netgo-vps" } else { "/etc/netgo" };
    let units = if vps {
        vec!["netgo-relay"]
    } else {
        vec!["netgo-ddns", "netgo-server", "netgo-helper"]
    };
    let value =
        serde_json::json!({"root":root,"configuration":config,"purge":purge,"services":units});
    if plan {
        return Ok(value);
    }
    #[cfg(not(target_os = "linux"))]
    return Err(Error::Invalid("linux_installation_required"));
    #[cfg(target_os = "linux")]
    {
        if unsafe { libc::geteuid() } != 0 {
            return Err(Error::Forbidden);
        }
        for unit in &units {
            let path = PathBuf::from(format!("/etc/systemd/system/{unit}.service"));
            if path.is_file() {
                checked("systemctl", &["disable", "--now", unit])?;
            }
        }
        if !vps {
            let config_path = Path::new(config).join("site.json");
            if config_path.is_file() {
                // Keep the configuration and binaries if cleanup cannot prove
                // ownership or the helper is still running, so it can be retried.
                crate::gateway::lifecycle::cleanup(
                    &operations::load(&config_path)?,
                    crate::gateway::lifecycle::helper_uid()?,
                )?;
            }
        }
        for unit in units {
            let path = PathBuf::from(format!("/etc/systemd/system/{unit}.service"));
            if path.is_file() {
                std::fs::remove_file(path)?;
            }
        }
        if !vps {
            let _ = checked("systemctl", &["disable", "--now", "netgo-acme.timer"]);
            for name in ["netgo-acme.timer", "netgo-acme.service"] {
                let path = PathBuf::from(format!("/etc/systemd/system/{name}"));
                if path.is_file() {
                    std::fs::remove_file(path)?;
                }
            }
        }
        for path in [
            PathBuf::from(root),
            PathBuf::from(if vps {
                "/usr/local/bin/ngv"
            } else {
                "/usr/local/bin/ng"
            }),
        ] {
            if path.is_symlink() || path.is_file() {
                std::fs::remove_file(path)?;
            } else if path.is_dir() {
                std::fs::remove_dir_all(path)?;
            }
        }
        if purge && Path::new(config).is_dir() {
            std::fs::remove_dir_all(config)?;
        }
        checked("systemctl", &["daemon-reload"])?;
        Ok(value)
    }
}
