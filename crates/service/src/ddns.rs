//! Cloudflare DDNS with an explicit WAN source and preservation of the previous record on failure.
use netgo_domain::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::PathBuf,
    time::{Duration, SystemTime},
};
const MAX_ADDRESS_BYTES: usize = 128;
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "ZoneID")]
    pub zone_id: String,
    #[serde(rename = "RecordID")]
    pub record_id: String,
    pub name: String,
    #[serde(rename = "Type")]
    pub record_type: String,
    pub token_file: PathBuf,
    #[serde(default)]
    pub interface: String,
    #[serde(default)]
    pub address_file: PathBuf,
    #[serde(default)]
    pub address_file_max_age_seconds: u64,
    #[serde(default)]
    pub probe_url: String,
    #[serde(default)]
    pub interval_seconds: u64,
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.zone_id.is_empty()
            || self.record_id.is_empty()
            || self.name.is_empty()
            || !["A", "AAAA"].contains(&self.record_type.as_str())
            || self.token_file.as_os_str().is_empty()
        {
            return Err(Error::Invalid("invalid_ddns_configuration"));
        }
        if !self.interface.is_empty() && !netgo_domain::valid_id(&self.interface) {
            return Err(Error::Invalid("invalid_wan_interface"));
        }
        Ok(())
    }
}
fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, d] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224 // Multicast, reserved space and the limited broadcast.
                && !(a == 100 && (64..=127).contains(&b)) // Shared CGNAT space.
                && !(a == 198 && matches!(b, 18 | 19)) // Benchmarking.
                && !(a == 192 && b == 0 && c == 0 && !matches!(d, 9 | 10))
                && !(a == 192 && b == 88 && c == 99) // Deprecated 6to4 relays.
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            // Publish ordinary global-unicast WAN addresses only. Special-purpose
            // protocol/transition ranges and IPv4-mapped addresses are not WANs.
            (a & 0xe000) == 0x2000
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && !matches!(a, 0x2002 | 0x3ffe)
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}
fn probe_client(config: &Config) -> Result<reqwest::Client> {
    let source = if config.record_type == "A" {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    };
    let builder = reqwest::Client::builder()
        .no_proxy()
        .local_address(source)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10));
    #[cfg(target_os = "linux")]
    let builder = if !config.interface.is_empty() {
        builder.interface(&config.interface)
    } else {
        builder
    };
    builder.build().map_err(|e| Error::Transport(e.to_string()))
}

async fn address(config: &Config) -> Result<IpAddr> {
    let text = if !config.address_file.as_os_str().is_empty() {
        let metadata = std::fs::symlink_metadata(&config.address_file)?;
        if !metadata.is_file() || metadata.len() > MAX_ADDRESS_BYTES as u64 {
            return Err(Error::Invalid("invalid_wan_address_file"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o022 != 0 {
                return Err(Error::Invalid("unsafe_wan_address_file"));
            }
        }
        let age = SystemTime::now()
            .duration_since(metadata.modified()?)
            .map_err(|_| Error::Invalid("future_wan_address_file"))?;
        if age.as_secs() > config.address_file_max_age_seconds.max(120) {
            return Err(Error::Invalid("stale_wan_address_file"));
        }
        let mut text = String::new();
        std::fs::File::open(&config.address_file)?
            .take(MAX_ADDRESS_BYTES as u64 + 1)
            .read_to_string(&mut text)?;
        if text.len() > MAX_ADDRESS_BYTES {
            return Err(Error::Invalid("invalid_wan_address_file"));
        }
        text
    } else {
        let client = probe_client(config)?;
        let endpoint = if config.probe_url.is_empty() {
            if config.record_type == "A" {
                "https://api.ipify.org"
            } else {
                "https://api6.ipify.org"
            }
        } else {
            &config.probe_url
        };
        let url = url::Url::parse(endpoint).map_err(|_| Error::Invalid("invalid_ddns_probe"))?;
        if url.scheme() != "https" {
            return Err(Error::Invalid("https_ddns_probe_required"));
        }
        let reply = client
            .get(url)
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if !reply.status().is_success() {
            return Err(Error::Unavailable("ddns_probe_failed"));
        }
        let bytes =
            crate::http_body::read(reply, MAX_ADDRESS_BYTES, "invalid_ddns_probe_response").await?;
        String::from_utf8(bytes).map_err(|_| Error::Invalid("invalid_ddns_probe_response"))?
    };
    let address: IpAddr = text
        .trim()
        .parse()
        .map_err(|_| Error::Invalid("invalid_public_address"))?;
    if !public(address) || (config.record_type == "A") != address.is_ipv4() {
        return Err(Error::Invalid("invalid_public_address"));
    }
    Ok(address)
}
pub async fn update(config: &Config) -> Result<bool> {
    config.validate()?;
    let address = address(config).await?;
    let token = zeroize::Zeroizing::new(std::fs::read_to_string(&config.token_file)?);
    if token.trim().len() < 16 {
        return Err(Error::Invalid("invalid_ddns_token"));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| Error::Transport(e.to_string()))?;
    let mut endpoint = url::Url::parse("https://api.cloudflare.com/client/v4/zones/").unwrap();
    endpoint
        .path_segments_mut()
        .map_err(|_| Error::Invalid("invalid_ddns_endpoint"))?
        .pop_if_empty()
        .push(&config.zone_id)
        .push("dns_records")
        .push(&config.record_id);
    let reply = client
        .get(endpoint.clone())
        .bearer_auth(token.trim())
        .send()
        .await
        .map_err(|e| Error::Transport(e.to_string()))?;
    if !reply.status().is_success() {
        return Err(Error::Unavailable("ddns_provider_failed"));
    }
    let value = crate::http_body::json(reply, "invalid_ddns_provider_response").await?;
    if value["success"] != true
        || value["result"]["type"] != config.record_type
        || value["result"]["name"] != config.name
    {
        return Err(Error::Invalid("ddns_record_mismatch"));
    }
    if value["result"]["content"] == address.to_string() {
        return Ok(false);
    }
    let body = serde_json::json!({"type":config.record_type,"name":config.name,"content":address.to_string(),"ttl":value["result"]["ttl"].as_u64().unwrap_or(120),"proxied":value["result"]["proxied"].as_bool().unwrap_or(false)});
    let response = client
        .put(endpoint)
        .bearer_auth(token.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| Error::Transport(e.to_string()))?;
    if !response.status().is_success() {
        return Err(Error::Unavailable("ddns_provider_failed"));
    }
    let value = crate::http_body::json(response, "invalid_ddns_provider_response").await?;
    if value["success"] != true || value["result"]["content"] != address.to_string() {
        return Err(Error::Unavailable("ddns_update_failed"));
    }
    Ok(true)
}
pub async fn run(config: Config) -> Result<()> {
    config.validate()?;
    let mut timer = tokio::time::interval(Duration::from_secs(
        config.interval_seconds.clamp(15, 86400),
    ));
    loop {
        tokio::select! {_=tokio::signal::ctrl_c()=>break,_=timer.tick()=>match update(&config).await{Ok(changed)=>tracing::info!(changed,"DDNS checked"),Err(error)=>tracing::warn!(%error,"DDNS retained previous record")}}
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/service/ddns.rs"]
mod tests;
