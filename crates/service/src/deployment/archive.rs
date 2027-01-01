//! Staged, bounded backup and restore for both site and relay installations.
use super::{RelayConfig, archive_error};
use crate::{certificates::TlsIdentity, relay::SiteLink};
use netgo_domain::{Error, Result, ServerConfig};
use netgo_store::Sqlite;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_ARCHIVE: u64 = 1024 * 1024 * 1024;
const MAX_CONFIG: u64 = 1024 * 1024;
const SITE: &[&str] = &[
    "site.json",
    "database.sqlite",
    "tls.crt",
    "tls.key",
    "remote.seed",
    "gateway.seed",
];
const EXTRA: &[&str] = &[
    crate::relay::IDENTITY,
    "ddns.json",
    "acme-renewal.json",
    "acme-account.json",
    "acme-staging.json",
    "ddns-token",
];
pub const VPS: &[&str; 3] = &["relay.json", "tls.crt", "tls.key"];

fn parent(path: &Path) -> Result<&Path> {
    match path.parent() {
        Some(p) if p.as_os_str().is_empty() => Ok(Path::new(".")),
        Some(p) => Ok(p),
        None => Err(Error::Invalid("invalid_configuration_path")),
    }
}

fn staging(target: &Path) -> Result<TempDir> {
    let parent = parent(target)?;
    fs::create_dir_all(parent)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".netgo-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir_in(parent)?)
}

#[derive(Default)]
struct Budget(u64);
impl Budget {
    fn claim(&mut self, name: &str, size: u64) -> Result<()> {
        if (name != "database.sqlite" && size > MAX_CONFIG) || size > MAX_ARCHIVE - self.0 {
            return Err(Error::Invalid("backup_too_large"));
        }
        if matches!(name, "remote.seed" | "gateway.seed") && size != 32 {
            return Err(Error::Invalid("invalid_signing_key"));
        }
        self.0 += size;
        Ok(())
    }
}

fn copy_exact(input: impl Read, output: &mut impl io::Write, size: u64) -> Result<()> {
    if io::copy(&mut input.take(size + 1), output)? != size {
        return Err(Error::Invalid("backup_size_mismatch"));
    }
    Ok(())
}

struct Archive {
    writer: ZipWriter<NamedTempFile>,
    budget: Budget,
}
impl Archive {
    fn new(output: &Path) -> Result<Self> {
        if output.try_exists()? {
            return Err(Error::Invalid("backup_target_exists"));
        }
        let file = NamedTempFile::new_in(parent(output)?)?;
        Ok(Self {
            writer: ZipWriter::new(file),
            budget: Budget::default(),
        })
    }

    fn add(&mut self, name: &str, input: impl Read, size: u64) -> Result<()> {
        self.budget.claim(name, size)?;
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600);
        self.writer
            .start_file(name, options)
            .map_err(archive_error)?;
        copy_exact(input, &mut self.writer, size)
    }

    fn file(&mut self, name: &str, path: &Path) -> Result<()> {
        let input = File::open(path)?;
        let size = input.metadata()?.len();
        self.add(name, input, size)
    }

    fn publish(self, output: &Path) -> Result<()> {
        let file = self.writer.finish().map_err(archive_error)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(output).map_err(|err| err.error)?;
        Ok(())
    }
}

pub(super) fn pairing(output: &Path, entries: [(&str, Vec<u8>); VPS.len()]) -> Result<()> {
    let mut archive = Archive::new(output)?;
    for (name, bytes) in entries {
        archive.add(name, bytes.as_slice(), bytes.len() as u64)?;
    }
    archive.publish(output)
}

fn read_config<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_CONFIG {
        return Err(Error::Invalid("configuration_too_large"));
    }
    Ok(serde_json::from_reader(io::BufReader::new(
        file.take(MAX_CONFIG + 1),
    ))?)
}

fn validate_site(path: &Path, config: &ServerConfig) -> Result<()> {
    config.validate()?;
    SiteLink::load(path, config)?;
    TlsIdentity::load(&config.tls_certificate, &config.tls_key)?.server()?;
    let seed: [u8; 32] = fs::read(path.with_file_name("gateway.seed"))?
        .try_into()
        .map_err(|_| Error::Invalid("invalid_signing_key"))?;
    if netgo_network::public_key(seed) != config.site.gateway_key {
        return Err(Error::Invalid("invalid_gateway_identity"));
    }
    Ok(())
}

pub fn backup(config_path: &Path, output: &Path) -> Result<()> {
    let root = parent(config_path)?;
    let mut archive = Archive::new(output)?;
    if let Ok(relay) = read_config::<RelayConfig>(config_path) {
        relay.acceptors()?;
        archive.file("relay.json", config_path)?;
        archive.file("tls.crt", &relay.certificate)?;
        archive.file("tls.key", &relay.key)?;
    } else {
        let config: ServerConfig = read_config(config_path)?;
        validate_site(config_path, &config)?;
        if !config.database.is_file() {
            return Err(Error::Invalid("invalid_database_path"));
        }
        let stage = staging(&config.database)?;
        let database = stage.path().join("database.sqlite");
        Sqlite::open(&config.database)?.snapshot(&database)?;
        Sqlite::validate_snapshot(&database)?;
        archive.file("site.json", config_path)?;
        archive.file("database.sqlite", &database)?;
        archive.file("tls.crt", &config.tls_certificate)?;
        archive.file("tls.key", &config.tls_key)?;
        archive.file("remote.seed", &config.signing_key)?;
        archive.file("gateway.seed", &root.join("gateway.seed"))?;
        for &name in EXTRA {
            let path = root.join(name);
            if name != "ddns-token" && path.is_file() {
                archive.file(name, &path)?;
                if name == "ddns.json" {
                    let ddns: crate::ddns::Config = read_config(&path)?;
                    archive.file("ddns-token", &ddns.token_file)?;
                }
            }
        }
    }
    archive.publish(output)
}

fn unpack(input: &Path, stage: &Path, require_vps: bool) -> Result<bool> {
    let mut archive = ZipArchive::new(File::open(input)?).map_err(archive_error)?;
    let vps = archive.len() == VPS.len();
    if require_vps && !vps {
        return Err(Error::Invalid("invalid_pairing_package"));
    }
    let required: &[&str] = if vps { VPS } else { SITE };
    if !vps && !(SITE.len()..=SITE.len() + EXTRA.len()).contains(&archive.len()) {
        return Err(Error::Invalid("invalid_backup"));
    }
    let mut budget = Budget::default();
    let mut names = BTreeSet::new();
    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(archive_error)?;
        let name = entry.name().map_err(archive_error)?.into_owned();
        if !(required.contains(&name.as_str()) || !vps && EXTRA.contains(&name.as_str()))
            || entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(Error::Invalid("invalid_backup_path"));
        }
        if !names.insert(name.clone()) {
            return Err(Error::Invalid("duplicate_backup_entry"));
        }
        budget.claim(&name, entry.size())?;
        entries.push((name, entry.size()));
    }
    if required.iter().any(|name| !names.contains(*name))
        || names.contains("ddns.json") != names.contains("ddns-token")
    {
        return Err(Error::Invalid("incomplete_backup"));
    }
    for (index, (name, size)) in entries.into_iter().enumerate() {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(stage.join(name))?;
        copy_exact(
            archive.by_index(index).map_err(archive_error)?,
            &mut file,
            size,
        )?;
        file.sync_all()?;
    }
    Ok(vps)
}

fn rewrite_relay(stage: &Path, root: &Path) -> Result<()> {
    let path = stage.join("relay.json");
    let mut config: RelayConfig = read_config(&path)?;
    config.certificate = stage.join("tls.crt");
    config.key = stage.join("tls.key");
    config.acceptors()?;
    config.certificate = root.join("tls.crt");
    config.key = root.join("tls.key");
    netgo_platform::vault::atomic_write(&path, &serde_json::to_vec_pretty(&config)?)
}

pub fn restore(input: &Path, root: &Path) -> Result<PathBuf> {
    if root.try_exists()? {
        return Err(Error::Invalid("fresh_restore_directory_required"));
    }
    let stage = staging(root)?;
    let dir = stage.path();
    let name = if unpack(input, dir, false)? {
        rewrite_relay(dir, root)?;
        "relay.json"
    } else {
        Sqlite::validate_snapshot(&dir.join("database.sqlite"))?;
        let path = dir.join("site.json");
        let mut config: ServerConfig = read_config(&path)?;
        config.tls_certificate = dir.join("tls.crt");
        config.tls_key = dir.join("tls.key");
        validate_site(&path, &config)?;
        config.database = root.join("database.sqlite");
        config.tls_certificate = root.join("tls.crt");
        config.tls_key = root.join("tls.key");
        config.signing_key = root.join("remote.seed");
        config.helper_socket = root.join("helper.sock");
        super::write_config(&path, &config)?;
        let ddns_path = dir.join("ddns.json");
        if ddns_path.is_file() {
            let mut ddns: crate::ddns::Config = read_config(&ddns_path)?;
            ddns.token_file = root.join("ddns-token");
            netgo_platform::vault::atomic_write(&ddns_path, &serde_json::to_vec_pretty(&ddns)?)?;
        }
        "site.json"
    };
    if root.try_exists()? {
        return Err(Error::Invalid("fresh_restore_directory_required"));
    }
    fs::rename(dir, root)?;
    Ok(root.join(name))
}

pub fn import_vps(input: &Path, root: &Path) -> Result<()> {
    let stage = staging(root)?;
    unpack(input, stage.path(), true)?;
    rewrite_relay(stage.path(), root)?;
    if !root.try_exists()? {
        fs::rename(stage.path(), root)?;
    } else {
        // Pairing can update an installed relay. Only owned files are replaced.
        for name in VPS {
            netgo_platform::vault::atomic_write(
                &root.join(name),
                &fs::read(stage.path().join(name))?,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations;
    #[test]
    fn staged_site_and_relay_round_trip() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/archive");
        fs::create_dir_all(&root).unwrap();
        let temp = tempfile::tempdir_in(root).unwrap();
        let root = temp.path();
        let config = operations::initialize(
            &root.join("site"),
            "127.0.0.1",
            10443,
            "local",
            "eth0",
            "192.168.0.0/24",
        )
        .unwrap();
        let original = operations::load(&config).unwrap();
        Sqlite::open(&original.database).unwrap();
        let zip = root.join("site.zip");
        backup(&config, &zip).unwrap();
        assert!(backup(&config, &zip).is_err());
        let dest = root.join("restored");
        let restored = operations::load(&restore(&zip, &dest).unwrap()).unwrap();
        assert_eq!(original.site.id, restored.site.id);
        assert_eq!(restored.database, dest.join("database.sqlite"));
        assert!(restore(&zip, &dest).is_err());
        Sqlite::validate_snapshot(&restored.database).unwrap();
        let bad = root.join("invalid");
        fs::write(&bad, b"invalid").unwrap();
        let unpublished = root.join("unpublished");
        assert!(restore(&bad, &unpublished).is_err());
        assert!(!unpublished.exists());

        let pairing = root.join("pair.zip");
        super::super::pair(&config, "192.0.2.1".parse().unwrap(), false, &pairing).unwrap();
        let site_zip = root.join("paired.zip");
        backup(&config, &site_zip).unwrap();
        let copy = root.join("paired");
        let site_config = restore(&site_zip, &copy).unwrap();
        assert!(
            crate::relay::SiteLink::load(&site_config, &operations::load(&site_config).unwrap())
                .unwrap()
                .is_some()
        );
        let relay = root.join("relay");
        import_vps(&pairing, &relay).unwrap();
        let zip = root.join("relay.zip");
        backup(&relay.join("relay.json"), &zip).unwrap();
        let target = root.join("relay-restored");
        let config: RelayConfig = read_config(&restore(&zip, &target).unwrap()).unwrap();
        assert_eq!(config.key, target.join("tls.key"));
        let paired = operations::load(&site_config).unwrap().site;
        assert_eq!(paired.candidates[0].stun_port, original.gateway_port());
        assert_eq!(paired.candidates[1].stun_port, config.stun.port());
        assert_eq!(paired.candidates[1].address, "192.0.2.1:24443");

        let incomplete = root.join("incomplete.zip");
        fs::remove_file(copy.join(crate::relay::IDENTITY)).unwrap();
        assert!(backup(&site_config, &incomplete).is_err());
        assert!(!incomplete.exists());

        let mismatched = root.join("mismatched.zip");
        let mut archive = Archive::new(&mismatched).unwrap();
        archive
            .file("relay.json", &relay.join("relay.json"))
            .unwrap();
        archive.file("tls.crt", &relay.join("tls.crt")).unwrap();
        archive.file("tls.key", &original.tls_key).unwrap();
        archive.publish(&mismatched).unwrap();
        let previous = fs::read(&config.key).unwrap();
        assert!(import_vps(&mismatched, &target).is_err());
        assert_eq!(fs::read(&config.key).unwrap(), previous);
        assert!(restore(&mismatched, &unpublished).is_err());
        assert!(!unpublished.exists());
    }

    #[test]
    fn backup_and_restore_share_limits() {
        let mut budget = Budget::default();
        assert!(budget.claim("site.json", MAX_CONFIG + 1).is_err());
        budget
            .claim("database.sqlite", MAX_ARCHIVE - MAX_CONFIG)
            .unwrap();
        budget.claim("site.json", MAX_CONFIG).unwrap();
        assert!(budget.claim("tls.crt", 1).is_err());
        assert!(copy_exact(&[0u8; 3][..], &mut io::sink(), 2).is_err());
        assert!(copy_exact(&[0u8; 1][..], &mut io::sink(), 2).is_err());
    }
}
