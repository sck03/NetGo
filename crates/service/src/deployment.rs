//! Owned installation, backups and VPS pairing. Existing data is preserved by default.
use crate::{operations, relay::RelayConfig};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use netgo_domain::{crypto, *};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
fn archive_error(error: impl std::fmt::Display) -> Error {
    Error::Platform(error.to_string())
}
pub fn write_config(path: &Path, config: &ServerConfig) -> Result<()> {
    config.validate()?;
    netgo_platform::vault::atomic_write(path, &serde_json::to_vec_pretty(config)?)
}
pub fn backup(config_path: &Path, output: &Path) -> Result<()> {
    if output.exists() {
        return Err(Error::Invalid("backup_target_exists"));
    }
    if serde_json::from_slice::<RelayConfig>(&std::fs::read(config_path)?).is_ok() {
        return backup_vps(config_path, output);
    }
    let config = operations::load(config_path)?;
    let parent = config
        .database
        .parent()
        .ok_or(Error::Invalid("invalid_database_path"))?;
    let stage = parent.join(format!(".backup-{}", crypto::id()));
    std::fs::create_dir_all(&stage)?;
    let database = stage.join("database.sqlite");
    let result = (|| -> Result<()> {
        netgo_store::Sqlite::open(&config.database)?.snapshot(&database)?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)?;
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600);
        for (name, path) in [
            ("site.json", config_path),
            ("database.sqlite", database.as_path()),
            ("tls.crt", config.tls_certificate.as_path()),
            ("tls.key", config.tls_key.as_path()),
            ("remote.seed", config.signing_key.as_path()),
            (
                "gateway.seed",
                config_path
                    .parent()
                    .unwrap_or(parent)
                    .join("gateway.seed")
                    .as_path(),
            ),
        ] {
            writer.start_file(name, options).map_err(archive_error)?;
            let mut file = std::fs::File::open(path)?;
            std::io::copy(&mut file, &mut writer)?;
        }
        let configuration_root = config_path
            .parent()
            .ok_or(Error::Invalid("invalid_configuration_path"))?;
        for name in [
            "rathole.toml",
            "ddns.json",
            "acme-renewal.json",
            "acme-account.json",
            "acme-staging.json",
        ] {
            let path = configuration_root.join(name);
            if path.is_file() {
                writer.start_file(name, options).map_err(archive_error)?;
                let mut file = std::fs::File::open(path)?;
                std::io::copy(&mut file, &mut writer)?;
            }
        }
        let ddns = configuration_root.join("ddns.json");
        if ddns.is_file() {
            let ddns: crate::ddns::Config = serde_json::from_slice(&std::fs::read(ddns)?)?;
            writer
                .start_file("ddns-token", options)
                .map_err(archive_error)?;
            let mut file = std::fs::File::open(ddns.token_file)?;
            std::io::copy(&mut file, &mut writer)?;
        }
        writer.finish().map_err(archive_error)?.sync_all()?;
        Ok(())
    })();
    let _ = std::fs::remove_file(database);
    let _ = std::fs::remove_dir(stage);
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result
}
fn backup_vps(config: &Path, output: &Path) -> Result<()> {
    let root = config
        .parent()
        .ok_or(Error::Invalid("invalid_configuration_path"))?;
    let result = (|| -> Result<()> {
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(output)?;
        let mut archive = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600);
        for name in ["relay.json", "tls.crt", "tls.key", "rathole.toml"] {
            archive.start_file(name, options).map_err(archive_error)?;
            archive.write_all(&std::fs::read(root.join(name))?)?;
        }
        archive.finish().map_err(archive_error)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result
}
pub fn restore(input: &Path, root: &Path) -> Result<PathBuf> {
    if root.exists() {
        return Err(Error::Invalid("fresh_restore_directory_required"));
    }
    let mut archive = zip::ZipArchive::new(std::fs::File::open(input)?).map_err(archive_error)?;
    if archive.len() == 4 {
        drop(archive);
        import_vps(input, root)?;
        let path = root.join("relay.json");
        let mut config: RelayConfig = serde_json::from_slice(&std::fs::read(&path)?)?;
        config.certificate = root.join("tls.crt");
        config.key = root.join("tls.key");
        netgo_platform::vault::atomic_write(&path, &serde_json::to_vec_pretty(&config)?)?;
        return Ok(path);
    }
    if !(6..=12).contains(&archive.len()) {
        return Err(Error::Invalid("invalid_backup"));
    }
    let allowed = [
        "site.json",
        "database.sqlite",
        "tls.crt",
        "tls.key",
        "remote.seed",
        "gateway.seed",
        "rathole.toml",
        "ddns.json",
        "acme-renewal.json",
        "acme-account.json",
        "acme-staging.json",
        "ddns-token",
    ];
    let mut records = std::collections::BTreeMap::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(archive_error)?;
        let name = entry.name().map_err(archive_error)?.into_owned();
        if !allowed.contains(&name.as_str())
            || entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(Error::Invalid("invalid_backup_path"));
        }
        total = total
            .checked_add(entry.size())
            .ok_or(Error::Invalid("backup_too_large"))?;
        if total > 1024 * 1024 * 1024 {
            return Err(Error::Invalid("backup_too_large"));
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        if records.insert(name, bytes).is_some() {
            return Err(Error::Invalid("duplicate_backup_entry"));
        }
    }
    if [
        "site.json",
        "database.sqlite",
        "tls.crt",
        "tls.key",
        "remote.seed",
        "gateway.seed",
    ]
    .iter()
    .any(|name| !records.contains_key(*name))
    {
        return Err(Error::Invalid("incomplete_backup"));
    }
    let mut config: ServerConfig = serde_json::from_slice(
        records
            .get("site.json")
            .ok_or(Error::Invalid("invalid_backup"))?,
    )?;
    config.database = root.join("database.sqlite");
    config.tls_certificate = root.join("tls.crt");
    config.tls_key = root.join("tls.key");
    config.signing_key = root.join("remote.seed");
    config.helper_socket = root.join("helper.sock");
    config.validate()?;
    if let Some(bytes) = records.get("ddns.json") {
        let mut ddns: crate::ddns::Config = serde_json::from_slice(bytes)?;
        if records.contains_key("ddns-token") {
            ddns.token_file = root.join("ddns-token");
        }
        records.insert("ddns.json".into(), serde_json::to_vec_pretty(&ddns)?);
    }
    records.insert("site.json".into(), serde_json::to_vec_pretty(&config)?);
    std::fs::create_dir_all(root)?;
    let result = (|| -> Result<PathBuf> {
        for (name, bytes) in &records {
            operations::private_write(&root.join(name), bytes)?;
        }
        netgo_store::Sqlite::open(&config.database)?;
        Ok(root.join("site.json"))
    })();
    if result.is_err() {
        for name in allowed {
            let _ = std::fs::remove_file(root.join(name));
        }
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(root.join(format!("database.sqlite{suffix}")));
        }
        let _ = std::fs::remove_dir(root);
    }
    result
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
    let noise = crypto::random_bytes::<32>();
    let public = netgo_network::public_key(noise);
    let control_token = crypto::id();
    let data_token = crypto::id();
    let signing = operations::signing_key(&config.signing_key)?;
    let site_key = crypto::encode(signing.verifying_key().as_bytes());
    let relay = RelayConfig {
        listen: std::net::SocketAddr::new(host, port),
        stun: std::net::SocketAddr::new(host, 3478),
        control: "127.0.0.1:24443".parse().unwrap(),
        wireguard: "127.0.0.1:28444".parse().unwrap(),
        certificate: "/etc/netgo-vps/tls.crt".into(),
        key: "/etc/netgo-vps/tls.key".into(),
        site_id: config.site.id.clone(),
        site_key,
    };
    let control_bind = if shared443 {
        "127.0.0.1:24443".into()
    } else {
        std::net::SocketAddr::new(host, 24443).to_string()
    };
    let server = format!(
        "[server]\nbind_addr = \"{}\"\n[server.transport]\ntype = \"noise\"\n[server.transport.noise]\nlocal_private_key = \"{}\"\n[server.services.control]\ntoken = \"{}\"\nbind_addr = \"{}\"\n[server.services.wireguard]\ntype = \"udp\"\ntoken = \"{}\"\nbind_addr = \"127.0.0.1:28444\"\n",
        std::net::SocketAddr::new(host, 27000),
        STANDARD.encode(noise),
        control_token,
        control_bind,
        data_token
    );
    let gateway = std::net::SocketAddr::new(config.listen.ip(), 18500);
    let client = format!(
        "[client]\nremote_addr = \"{}\"\n[client.transport]\ntype = \"noise\"\n[client.transport.noise]\nremote_public_key = \"{}\"\n[client.services.control]\ntoken = \"{}\"\nlocal_addr = \"{}\"\n[client.services.wireguard]\ntype = \"udp\"\ntoken = \"{}\"\nlocal_addr = \"{}\"\n",
        std::net::SocketAddr::new(host, 27000),
        public,
        control_token,
        config.listen,
        data_token,
        gateway
    );
    let file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().unix_permissions(0o600);
    for (name, bytes) in [
        ("relay.json", serde_json::to_vec_pretty(&relay)?),
        ("tls.crt", certificate.as_bytes().to_vec()),
        ("tls.key", signing_key.serialize_pem().into_bytes()),
        ("rathole.toml", server.into_bytes()),
    ] {
        zip.start_file(name, options).map_err(archive_error)?;
        zip.write_all(&bytes)?;
    }
    zip.finish().map_err(archive_error)?.sync_all()?;
    let parent = config_path
        .parent()
        .ok_or(Error::Invalid("invalid_configuration_path"))?;
    netgo_platform::vault::atomic_write(&parent.join("rathole.toml"), client.as_bytes())?;
    config.site.config_revision = config
        .site
        .config_revision
        .checked_add(1)
        .ok_or(Error::Invalid("configuration_revision_overflow"))?;
    config
        .site
        .candidates
        .retain(|candidate| candidate.kind != "auxiliary");
    config.site.candidates.push(Candidate {
        id: "vps".into(),
        address: std::net::SocketAddr::new(host, if shared443 { 443 } else { 24443 }).to_string(),
        kind: "auxiliary".into(),
    });
    config.site.relays = vec![RelayEndpoint {
        address: relay_address,
        ca: certificate,
    }];
    config.site.auxiliary_relay = host.to_string();
    write_config(config_path, &config)
}
pub fn import_vps(input: &Path, root: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(input)?).map_err(archive_error)?;
    if archive.len() != 4 {
        return Err(Error::Invalid("invalid_pairing_package"));
    }
    let mut records = std::collections::BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(archive_error)?;
        let name = entry.name().map_err(archive_error)?.into_owned();
        if !["relay.json", "tls.crt", "tls.key", "rathole.toml"].contains(&name.as_str())
            || entry.size() > 1_048_576
        {
            return Err(Error::Invalid("invalid_pairing_entry"));
        }
        let mut bytes = vec![];
        entry.read_to_end(&mut bytes)?;
        if records.insert(name, bytes).is_some() {
            return Err(Error::Invalid("duplicate_pairing_entry"));
        }
    }
    serde_json::from_slice::<RelayConfig>(
        records
            .get("relay.json")
            .ok_or(Error::Invalid("invalid_pairing_package"))?,
    )?;
    std::fs::create_dir_all(root)?;
    for (name, bytes) in records {
        netgo_platform::vault::atomic_write(&root.join(name), &bytes)?;
    }
    Ok(())
}
fn checked(command: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(command).args(args).status()?;
    if !status.success() {
        return Err(Error::Platform(format!("{command} failed")));
    }
    Ok(())
}
pub fn install(source: &Path, vps: bool, plan: bool) -> Result<serde_json::Value> {
    let destination = PathBuf::from(if vps { "/opt/netgo-vps" } else { "/opt/netgo" });
    let config = if vps { "/etc/netgo-vps" } else { "/etc/netgo" };
    let binaries = if vps {
        vec!["netgo-relay", "netgoctl", "rathole"]
    } else {
        vec![
            "netgo-server",
            "netgo-helper",
            "netgoctl",
            "netgo-ddns",
            "netgo-dns-hook",
            "rathole",
        ]
    };
    let value = serde_json::json!({"source":source,"destination":destination,"configuration":config,"binaries":binaries,"services":if vps{vec!["netgo-rathole","netgo-relay"]}else{vec!["netgo-helper","netgo-server","netgo-rathole-client","netgo-ddns"]}});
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
        let uid = String::from_utf8(Command::new("id").args(["-u", "netgo"]).output()?.stdout)
            .map_err(archive_error)?
            .trim()
            .to_owned();
        let data = if vps {
            "/var/lib/netgo-vps"
        } else {
            "/var/lib/netgo"
        };
        std::fs::create_dir_all(data)?;
        checked("chown", &["netgo:netgo", data])?;
        checked("chmod", &["750", data, config])?;
        checked("chgrp", &["netgo", config])?;
        for entry in std::fs::read_dir(config)? {
            let path = entry?.path();
            if path.is_file() && !path.is_symlink() {
                checked(
                    "chgrp",
                    &[
                        "netgo",
                        path.to_str().ok_or(Error::Invalid("invalid_config_path"))?,
                    ],
                )?;
                checked(
                    "chmod",
                    &[
                        "640",
                        path.to_str().ok_or(Error::Invalid("invalid_config_path"))?,
                    ],
                )?;
            }
        }
        let units = if vps {
            vec![
                (
                    "netgo-rathole",
                    format!("{}/rathole {config}/rathole.toml", destination.display()),
                ),
                (
                    "netgo-relay",
                    format!(
                        "{}/netgo-relay --config {config}/relay.json",
                        destination.display()
                    ),
                ),
            ]
        } else {
            vec![
                (
                    "netgo-helper",
                    format!(
                        "{}/netgo-helper --config {config}/site.json --allow-uid {uid}",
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
                    "netgo-rathole-client",
                    format!("{}/rathole {config}/rathole.toml", destination.display()),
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
            let condition = if name.contains("rathole") {
                format!("ConditionPathExists={config}/rathole.toml\n")
            } else if name == "netgo-ddns" {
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
                "User=root\nGroup=netgo\nRuntimeDirectory=netgo\nRuntimeDirectoryMode=0750\nCapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_CHOWN CAP_DAC_READ_SEARCH\n"
            } else {
                "User=netgo\nGroup=netgo\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nProtectSystem=strict\nProtectHome=true\nPrivateTmp=true\n"
            };
            let unit = format!(
                "[Unit]\nDescription=NetGo Rust {name}\nAfter=network-online.target\nWants=network-online.target\n{condition}{dependencies}[Service]\n{privileges}ExecStart={command}\nRestart=on-failure\nRestartSec=3\nNoNewPrivileges=true\nUMask=0027\nReadWritePaths={data}\n[Install]\nWantedBy=multi-user.target\n"
            );
            operations::private_write(
                &PathBuf::from(format!("/etc/systemd/system/{name}.service")),
                unit.as_bytes(),
            )?;
        }
        checked("systemctl", &["daemon-reload"])?;
        if !vps {
            for(name,text)in[("netgo-acme.service",format!("[Unit]\nDescription=NetGo ACME renewal\nConditionPathExists=/etc/netgo/acme-renewal.json\n[Service]\nType=oneshot\nExecStart={}/netgoctl acme-renew\n",destination.display())),("netgo-acme.timer","[Unit]\nDescription=NetGo certificate maintenance\n[Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n[Install]\nWantedBy=timers.target\n".into())]{operations::private_write(&PathBuf::from(format!("/etc/systemd/system/{name}")),text.as_bytes())?;}
            checked("systemctl", &["daemon-reload"])?;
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
pub fn service(action: &str, vps: bool) -> Result<()> {
    if !["start", "stop", "restart", "status"].contains(&action) {
        return Err(Error::Invalid("invalid_service_action"));
    }
    #[cfg(target_os = "linux")]
    if ["start", "restart"].contains(&action) && unsafe { libc::geteuid() } == 0 {
        let root = Path::new(if vps { "/etc/netgo-vps" } else { "/etc/netgo" });
        if root.is_dir() {
            checked("chgrp", &["netgo", root.to_str().unwrap()])?;
            checked("chmod", &["750", root.to_str().unwrap()])?;
            for file in std::fs::read_dir(root)? {
                let path = file?.path();
                if path.is_file() && !path.is_symlink() {
                    checked(
                        "chgrp",
                        &[
                            "netgo",
                            path.to_str()
                                .ok_or(Error::Invalid("invalid_configuration_path"))?,
                        ],
                    )?;
                    checked("chmod", &["640", path.to_str().unwrap()])?;
                }
            }
        }
        if !vps && root.join("site.json").is_file() {
            let config = operations::load(&root.join("site.json"))?;
            let parent = config
                .database
                .parent()
                .ok_or(Error::Invalid("invalid_database_path"))?;
            std::fs::create_dir_all(parent)?;
            checked(
                "chown",
                &[
                    "netgo:netgo",
                    parent
                        .to_str()
                        .ok_or(Error::Invalid("invalid_database_path"))?,
                ],
            )?;
            checked("chmod", &["750", parent.to_str().unwrap()])?;
            for path in [
                config.database.clone(),
                PathBuf::from(format!("{}-wal", config.database.display())),
                PathBuf::from(format!("{}-shm", config.database.display())),
            ] {
                if path.is_file() && !path.is_symlink() {
                    checked("chown", &["netgo:netgo", path.to_str().unwrap()])?;
                    checked("chmod", &["660", path.to_str().unwrap()])?;
                }
            }
        }
    }
    let mut units = if vps {
        vec!["netgo-rathole", "netgo-relay"]
    } else {
        vec!["netgo-helper", "netgo-server"]
    };
    if !vps {
        for (name, path) in [
            ("netgo-rathole-client", "/etc/netgo/rathole.toml"),
            ("netgo-ddns", "/etc/netgo/ddns.json"),
        ] {
            if Path::new(path).is_file() {
                units.push(name);
            }
        }
    }
    if action == "stop" {
        units.reverse();
    }
    for unit in units {
        checked("systemctl", &[action, unit])?;
    }
    Ok(())
}
pub fn uninstall(vps: bool, purge: bool, plan: bool) -> Result<serde_json::Value> {
    let root = if vps { "/opt/netgo-vps" } else { "/opt/netgo" };
    let config = if vps { "/etc/netgo-vps" } else { "/etc/netgo" };
    let units = if vps {
        vec!["netgo-rathole", "netgo-relay"]
    } else {
        vec![
            "netgo-helper",
            "netgo-server",
            "netgo-rathole-client",
            "netgo-ddns",
        ]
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
        for unit in units {
            let _ = checked("systemctl", &["disable", "--now", unit]);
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
