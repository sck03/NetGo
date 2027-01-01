//! Configuration, credentials and deployment operations. All writes are explicit and atomic.
#[cfg(feature = "site")]
use crate::{Service, gateway::HelperClient};
use ed25519_dalek::SigningKey;
use netgo_domain::{crypto, *};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(Error::Invalid("linked_private_file"));
    }
    let parent = path
        .parent()
        .ok_or(Error::Invalid("invalid_private_path"))?;
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".netgo-{}.tmp", crypto::id()));
    let operation = || -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        if path.exists() {
            return Err(Error::Invalid("private_file_already_exists"));
        }
        std::fs::rename(&temp, path)?;
        Ok(())
    };
    let result = operation();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
pub fn signing_key(path: &Path) -> Result<SigningKey> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let bytes = crypto::random_bytes::<32>();
            private_write(path, &bytes)?;
            bytes.to_vec()
        }
        Err(error) => return Err(error.into()),
    };
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Error::Invalid("invalid_signing_key"))?;
    Ok(SigningKey::from_bytes(&seed))
}
#[cfg(feature = "site")]
pub fn service(config: ServerConfig) -> Result<Service> {
    use netgo_store::Sqlite;
    use std::sync::Arc;
    config.validate()?;
    let repository = Arc::new(Sqlite::open(&config.database)?);
    let key = Arc::new(signing_key(&config.signing_key)?);
    let gate = Arc::new(HelperClient {
        socket: config.helper_socket.clone(),
    });
    Ok(Service {
        repository,
        config: Arc::new(config),
        signing_key: key,
        gate,
        started: std::time::Instant::now(),
        metrics: Arc::new(crate::metrics::Metrics::default()),
    })
}
pub fn load(path: &Path) -> Result<ServerConfig> {
    let bytes = std::fs::read(path)?;
    if bytes.len() > 1_048_576 {
        return Err(Error::Invalid("configuration_too_large"));
    }
    let config: ServerConfig = serde_json::from_slice(&bytes)?;
    config.validate()?;
    Ok(config)
}
pub fn initialize(
    root: &Path,
    host: &str,
    port: u16,
    name: &str,
    lan: &str,
    local: &str,
) -> Result<PathBuf> {
    let host_ip: std::net::IpAddr = host
        .parse()
        .map_err(|_| Error::Invalid("numeric_server_ip_required"))?;
    if port == 0 || !valid_id(lan) {
        return Err(Error::Invalid("invalid_configuration"));
    }
    let path = root.join("site.json");
    if path.exists() {
        return Err(Error::Invalid("site_already_initialized"));
    }
    std::fs::create_dir_all(root)?;
    let rcgen::CertifiedKey {
        cert,
        signing_key: tls_key,
    } = rcgen::generate_simple_self_signed(vec![host.into(), "localhost".into()])
        .map_err(|e| Error::Platform(e.to_string()))?;
    let pem = cert.pem();
    private_write(&root.join("tls.crt"), pem.as_bytes())?;
    private_write(&root.join("tls.key"), tls_key.serialize_pem().as_bytes())?;
    let origin = format!(
        "https://{}:{port}",
        if host_ip.is_ipv6() {
            format!("[{host}]")
        } else {
            host.into()
        }
    );
    let gateway_seed = crypto::random_bytes::<32>();
    private_write(&root.join("gateway.seed"), &gateway_seed)?;
    let gateway_key = netgo_network::public_key(gateway_seed);
    signing_key(&root.join("remote.seed"))?;
    let installed = root == Path::new("/etc/netgo");
    let database = if installed {
        PathBuf::from("/var/lib/netgo/netgo.sqlite")
    } else {
        root.join("netgo.sqlite")
    };
    let config = ServerConfig {
        site: Profile {
            protocol: PROTOCOL,
            config_revision: 1,
            id: crypto::id(),
            name: name.into(),
            origin,
            candidates: vec![Candidate {
                id: "lan".into(),
                address: std::net::SocketAddr::new(host_ip, port).to_string(),
                kind: "direct".into(),
                stun_port: netgo_domain::GATEWAY_PORT,
            }],
            ca: pem,
            gateway_ip: "100.96.0.1".into(),
            gateway_peer_id: crypto::hash(&gateway_key),
            internet_dns: vec![],
            gateway_key,
            gateway_candidates: vec![
                std::net::SocketAddr::new(host_ip, netgo_domain::GATEWAY_PORT).to_string(),
            ],
            relays: vec![],
        },
        listen: std::net::SocketAddr::new(host_ip, port),
        database,
        tls_certificate: root.join("tls.crt"),
        tls_key: root.join("tls.key"),
        signing_key: root.join("remote.seed"),
        helper_socket: if installed {
            PathBuf::from("/run/netgo/helper.sock")
        } else {
            root.join("helper.sock")
        },
        interface: "ng0".into(),
        lan_interface: lan.into(),
        overlay_cidr: "100.96.0.0/16".parse().expect("constant CIDR"),
        local_cidrs: vec![
            local
                .parse()
                .map_err(|_| Error::Invalid("invalid_lan_cidr"))?,
        ],
        lease_seconds: 30,
        bypass: Bypass::default(),
    };
    config.validate()?;
    private_write(&path, &serde_json::to_vec_pretty(&config)?)?;
    Ok(path)
}
pub fn doctor(config: &ServerConfig) -> serde_json::Value {
    let files = [
        ("database", &config.database),
        ("certificate", &config.tls_certificate),
        ("private_key", &config.tls_key),
        ("remote_identity", &config.signing_key),
    ];
    let checks:Vec<_>=files.into_iter().map(|(name,path)|serde_json::json!({"name":name,"status":if path.is_file() {"ok"} else {"missing"}})).collect();
    serde_json::json!({"version":VERSION,"protocol":PROTOCOL,"schema":SCHEMA,"site_id":config.site.id,"checks":checks})
}
