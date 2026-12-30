//! Linux gateway ownership and teardown. Shared sysctls are prerequisites, not
//! state we can safely restore while another VPN or container engine is running.
use super::nft;
use netgo_domain::{Error, NetworkPolicy, Result, ServerConfig};
use serde_json::Value;
#[cfg(target_os = "linux")]
mod socket;
#[cfg(target_os = "linux")]
pub use socket::{helper_uid, remove_stale_socket};

const TABLE: u64 = 51820;
const PRIORITY: u64 = 18500;
const PROTOCOL: u64 = 248;
const CONFLICT: &str = "NetGo gateway ownership conflict: inspect nft table inet netgo, ip -4 route show table 51820 and ip -4 rule show; remove or relocate conflicting objects explicitly";

trait Commands {
    fn run(&mut self, program: &str, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>>;
    fn forwarding_enabled(&self) -> Result<bool>;
}

struct System;
impl Commands for System {
    fn run(&mut self, program: &str, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        let mut command = std::process::Command::new(program);
        command.args(args);
        netgo_platform::process::run(command, input, std::time::Duration::from_secs(2))
            .map(|output| output.stdout)
    }
    fn forwarding_enabled(&self) -> Result<bool> {
        Ok(std::fs::read_to_string("/proc/sys/net/ipv4/ip_forward")?.trim() == "1")
    }
}

/// Keep this process-wide lock for the helper's complete lifetime. The fixed
/// path also serializes helpers with different configuration/socket paths.
#[cfg(target_os = "linux")]
pub struct GatewayLock(std::fs::File);

#[cfg(target_os = "linux")]
impl GatewayLock {
    pub fn acquire() -> Result<Self> {
        use std::os::{
            fd::AsRawFd,
            unix::fs::{MetadataExt, OpenOptionsExt},
        };
        let directory = std::path::Path::new("/run/netgo");
        std::fs::create_dir_all(directory)?;
        let metadata = directory.symlink_metadata()?;
        if !metadata.is_dir() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(Error::Platform(
                "/run/netgo must be a root-owned directory without group/other write access".into(),
            ));
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(directory.join("gateway.lock"))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(Error::Platform(
                "unsafe NetGo gateway lock ownership or permissions".into(),
            ));
        }
        // SAFETY: the descriptor belongs to this live File. Closing it releases
        // the flock, including after a crash; never unlink a live lock file.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(Error::Unavailable("helper_already_running"));
        }
        Ok(Self(file))
    }
}

#[cfg(target_os = "linux")]
impl Drop for GatewayLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: self retains the open descriptor until Drop returns.
        let _ = unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let text = value.as_str()?;
        text.strip_prefix("0x").map_or_else(
            || text.parse().ok(),
            |hex| u64::from_str_radix(hex, 16).ok(),
        )
    })
}

fn json(commands: &mut impl Commands, program: &str, args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_slice(&commands.run(program, args, None)?)?)
}

fn rules(commands: &mut impl Commands) -> Result<Vec<Value>> {
    let value = json(commands, "ip", &["-j", "-N", "-4", "rule", "show"])?;
    value.as_array().cloned().ok_or(Error::Schema)
}

fn routes(commands: &mut impl Commands) -> Result<Vec<Value>> {
    // Querying an empty numbered table directly fails on Linux. A filtered
    // snapshot of all tables also distinguishes absence from an inspection error.
    let value = json(
        commands,
        "ip",
        &["-j", "-N", "-4", "route", "show", "table", "all"],
    )?;
    Ok(value
        .as_array()
        .ok_or(Error::Schema)?
        .iter()
        .filter(|route| number(&route["table"]) == Some(TABLE))
        .cloned()
        .collect())
}

fn owned_rule(rule: &Value) -> bool {
    number(&rule["priority"]) == Some(PRIORITY)
        && number(&rule["table"]) == Some(TABLE)
        && number(&rule["protocol"]) == Some(PROTOCOL)
        && number(&rule["fwmark"]) == Some(TABLE)
        && number(&rule["fwmask"]).is_none_or(|mask| mask == u32::MAX as u64)
}

fn owned_table(config: &ServerConfig, commands: &mut impl Commands) -> Result<bool> {
    let tables = json(commands, "nft", &["-j", "list", "tables"])?;
    let exists = tables["nftables"]
        .as_array()
        .ok_or(Error::Schema)?
        .iter()
        .any(|row| row["table"]["family"] == "inet" && row["table"]["name"] == "netgo");
    if !exists {
        return Ok(false);
    }
    // Query only this empty marker chain, not the potentially large ruleset.
    let marker = json(
        commands,
        "nft",
        &["-j", "list", "chain", "inet", "netgo", "ownership"],
    )
    .map_err(|_| Error::Platform(CONFLICT.into()))?;
    let owner = format!("netgo:{}", config.site.id);
    if !marker["nftables"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            let chain = &row["chain"];
            chain["family"] == "inet"
                && chain["table"] == "netgo"
                && chain["name"] == "ownership"
                && chain["comment"] == owner
        })
    }) {
        return Err(Error::Platform(CONFLICT.into()));
    }
    Ok(true)
}

fn remove_routes(commands: &mut impl Commands) -> Result<()> {
    let mut failure = None;
    for _ in rules(commands)?.iter().filter(|rule| owned_rule(rule)) {
        if let Err(error) = commands.run(
            "ip",
            &[
                "-4", "rule", "del", "priority", "18500", "fwmark", "51820", "table", "51820",
                "protocol", "248",
            ],
            None,
        ) {
            failure.get_or_insert(error);
        }
    }
    if routes(commands)?
        .iter()
        .any(|route| number(&route["protocol"]) == Some(PROTOCOL))
    {
        if let Err(error) = commands.run(
            "ip",
            &["-4", "route", "flush", "table", "51820", "protocol", "248"],
            None,
        ) {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn teardown_with(config: &ServerConfig, commands: &mut impl Commands) -> Result<()> {
    if !owned_table(config, commands)? {
        return Ok(());
    }
    // Retain the ownership marker if route cleanup fails, so a later invocation
    // can retry safely. Never flush the whole policy table or an unmarked table.
    remove_routes(commands)?;
    commands.run("nft", &["delete", "table", "inet", "netgo"], None)?;
    Ok(())
}

fn apply_with(
    config: &ServerConfig,
    policy: &NetworkPolicy,
    installed: Option<&NetworkPolicy>,
    commands: &mut impl Commands,
) -> Result<()> {
    if !owned_table(config, commands)? {
        return Err(Error::Platform(CONFLICT.into()));
    }
    if let Some(batch) = nft::update(config, policy, installed)? {
        commands.run("nft", &["-f", "-"], Some(batch.as_bytes()))?;
    }
    Ok(())
}

fn prepare_with(config: &ServerConfig, commands: &mut impl Commands) -> Result<()> {
    teardown_with(config, commands)?;
    if !commands.forwarding_enabled()? {
        return Err(Error::Platform("IPv4 forwarding is disabled; enable it explicitly with sudo sysctl -w net.ipv4.ip_forward=1 and persist it in your system network configuration before starting NetGo".into()));
    }
    // A previous NetGo process has now been reclaimed. Everything remaining in
    // these reserved slots belongs to someone else and must never be replaced.
    if !routes(commands)?.is_empty()
        || rules(commands)?.iter().any(|rule| {
            number(&rule["priority"]) == Some(PRIORITY) || number(&rule["table"]) == Some(TABLE)
        })
    {
        return Err(Error::Platform(CONFLICT.into()));
    }
    let batch = nft::update(config, &NetworkPolicy::default(), None)?.ok_or(Error::Schema)?;
    if let Err(error) = commands.run("nft", &["-f", "-"], Some(batch.as_bytes())) {
        // A timed-out process may have committed the atomic nft transaction.
        // Inspect its marker before rolling back any uncertain side effects.
        if let Err(rollback) = teardown_with(config, commands) {
            return Err(Error::Platform(format!(
                "gateway preparation: {error:?}; rollback: {rollback:?}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn setup_routes_with(config: &ServerConfig, commands: &mut impl Commands) -> Result<()> {
    if !config.bypass.enabled {
        return Ok(());
    }
    if !owned_table(config, commands)? {
        return Err(Error::Platform(CONFLICT.into()));
    }
    let mut operation = || -> Result<()> {
        commands.run(
            "ip",
            &[
                "-4",
                "route",
                "add",
                "default",
                "via",
                &config.bypass.gateway,
                "dev",
                &config.lan_interface,
                "table",
                "51820",
                "protocol",
                "248",
            ],
            None,
        )?;
        let mut routes = std::collections::BTreeSet::new();
        for (cidr, interface) in config
            .local_cidrs
            .iter()
            .map(|cidr| (cidr.to_string(), config.lan_interface.as_str()))
            .chain(std::iter::once((
                config.overlay_cidr.to_string(),
                config.interface.as_str(),
            )))
        {
            if routes.insert(cidr.clone()) {
                commands.run(
                    "ip",
                    &[
                        "-4", "route", "add", &cidr, "dev", interface, "table", "51820",
                        "protocol", "248",
                    ],
                    None,
                )?;
            }
        }
        // Publish the rule last: marked traffic cannot enter an incomplete table.
        commands.run(
            "ip",
            &[
                "-4", "rule", "add", "priority", "18500", "fwmark", "51820", "table", "51820",
                "protocol", "248",
            ],
            None,
        )?;
        Ok(())
    };
    if let Err(error) = operation() {
        if let Err(rollback) = remove_routes(commands) {
            return Err(Error::Platform(format!(
                "gateway setup: {error:?}; rollback: {rollback:?}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

/// Caller must hold GatewayLock. Installs an empty fail-closed policy before TUN startup.
pub fn prepare(config: &ServerConfig) -> Result<()> {
    prepare_with(config, &mut System)
}

/// Caller must hold GatewayLock and have created the TUN interface first.
pub fn setup_routes(config: &ServerConfig) -> Result<()> {
    setup_routes_with(config, &mut System)
}

/// Caller must hold GatewayLock. Recheck ownership before every policy update.
pub fn apply(
    config: &ServerConfig,
    policy: &NetworkPolicy,
    installed: Option<&NetworkPolicy>,
) -> Result<()> {
    apply_with(config, policy, installed, &mut System)
}

/// Final teardown differs from Clear, which keeps a running gateway fail-closed.
pub fn teardown(config: &ServerConfig) -> Result<()> {
    teardown_with(config, &mut System)
}

#[cfg(target_os = "linux")]
pub fn cleanup(config: &ServerConfig, uid: u32) -> Result<()> {
    let _lock = GatewayLock::acquire()?;
    remove_stale_socket(&config.helper_socket, uid)?;
    teardown(config)
}

#[cfg(test)]
mod tests;
