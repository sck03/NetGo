//! Persistent direct identity and local grants. Site credentials never enter this registry.
use ed25519_dalek::SigningKey;
use netgo_domain::{Error, Result, capabilities_valid, crypto, now};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::CString,
    sync::{Arc, Mutex, Weak},
};
use tokio_util::sync::CancellationToken;

/// Explicit opt-in to selecting the local interface again after login.
pub const AUTO_ADDRESS: &str = "auto";

/// A fixed interface is never substituted with an automatic or wildcard bind.
/// UDP connect asks the OS for the route without sending a datagram.
pub fn local_address(choice: &str) -> Result<String> {
    let ip = if choice == AUTO_ADDRESS {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
        socket
            .connect("192.0.2.1:9")
            .and_then(|_| socket.local_addr())
            .map_err(|_| Error::Unavailable("sharing_address_unavailable"))?
            .ip()
    } else {
        choice
            .parse()
            .map_err(|_| Error::Invalid("numeric_direct_address_required"))?
    };
    if !direct_ip(ip) {
        return Err(Error::Invalid("numeric_direct_address_required"));
    }
    Ok(ip.to_string())
}

/// The native API separates address and port with '@'. Present ordinary
/// socket addresses in the desktop form, including bracketed IPv6.
pub fn mapping_from_socket(value: &str) -> Result<String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let socket: std::net::SocketAddr = value
        .parse()
        .map_err(|_| Error::Invalid("invalid_direct_mapping"))?;
    if !direct_ip(socket.ip()) || socket.port() == 0 {
        return Err(Error::Invalid("invalid_direct_mapping"));
    }
    Ok(format!("{}@{}", socket.ip(), socket.port()))
}

pub fn mapping_socket(value: &str) -> Result<std::net::SocketAddr> {
    let invalid = || Error::Invalid("invalid_direct_mapping");
    let (host, port) = value.rsplit_once('@').ok_or_else(invalid)?;
    let socket = std::net::SocketAddr::new(
        host.parse().map_err(|_| invalid())?,
        port.parse().map_err(|_| invalid())?,
    );
    if !direct_ip(socket.ip()) {
        return Err(invalid());
    }
    if socket.port() == 0 {
        return Err(Error::Invalid("invalid_direct_port"));
    }
    Ok(socket)
}

/// A direct invitation names one interface. A wildcard must never turn a
/// saved share into a listener on every network after login.
pub(super) fn direct_ip(address: std::net::IpAddr) -> bool {
    let address = address.to_canonical();
    !address.is_unspecified()
        && !address.is_multicast()
        && !matches!(address, std::net::IpAddr::V4(v4) if v4.is_broadcast())
}

#[cfg(test)]
mod tests;
pub struct Identity {
    pub key: SigningKey,
    pub code: CString,
}
impl Identity {
    pub fn new(seed: [u8; 32]) -> Arc<Self> {
        let key = SigningKey::from_bytes(&seed);
        let code = CString::new(crypto::encode(key.verifying_key().as_bytes()))
            .expect("encoded public keys have no NUL bytes");
        Arc::new(Self { key, code })
    }
    /// Validate the target before prompting for LAN access or opening a socket.
    pub fn destination(&self, value: &str) -> Result<(std::net::SocketAddr, [u8; 32])> {
        let invalid = || Error::Invalid("invalid_direct_invitation");
        if value.len() > 128 {
            return Err(invalid());
        }
        let mut fields = value.split('@');
        if fields.next() != Some("NGD1") {
            return Err(invalid());
        }
        let address = fields
            .next()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let port = fields
            .next()
            .ok_or_else(invalid)?
            .parse::<u16>()
            .map_err(|_| invalid())?;
        let key = crypto::fixed::<32>(fields.next().ok_or_else(invalid)?).map_err(|_| invalid())?;
        if port == 0 || fields.next().is_some() || !direct_ip(address) {
            return Err(invalid());
        }
        if key == self.key.verifying_key().to_bytes() {
            return Err(Error::Invalid("cannot_connect_this_device"));
        }
        Ok((std::net::SocketAddr::new(address, port), key))
    }
}
/// Platform storage owns its resources for as long as the device holds this port.
/// Methods may be called from session workers and must persist each write atomically.
pub trait DeviceStore: Send + Sync {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>>;
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()>;
    fn startup(&self, enabled: bool) -> Result<()> {
        if enabled {
            Err(Error::Invalid("direct_startup_unavailable"))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub caps: u32,
    pub issued: i64,
    pub expires: i64,
}
impl Grant {
    fn valid(&self, at: i64) -> bool {
        self.issued <= at && at < self.expires && capabilities_valid(self.caps)
    }
    fn allows(&self, caps: u32, at: i64) -> bool {
        self.valid(at) && caps & !self.caps == 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeviceSnapshot {
    pub host: String,
    pub devices: BTreeMap<String, Grant>,
    pub resume: String,
    pub mapping: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    devices: BTreeMap<String, Grant>,
    #[serde(default)]
    resume: String,
    #[serde(default)]
    mapping: String,
    // A session must never extend the life of a grant (or vice versa).
    #[serde(skip)]
    active: Vec<(String, Weak<CancellationToken>)>,
}
pub struct Device {
    pub identity: Arc<Identity>,
    store: Arc<dyn DeviceStore>,
    state: Mutex<State>,
}
impl Device {
    pub fn new(store: Arc<dyn DeviceStore>) -> Result<Self> {
        let seed = match store.read("identity")? {
            Some(bytes) => bytes
                .try_into()
                .map_err(|_| Error::Invalid("direct_identity_corrupt"))?,
            None => {
                let seed = crypto::random_bytes::<32>();
                store.write("identity", &seed)?;
                seed
            }
        };
        let mut state: State = store
            .read("devices")?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?
            .unwrap_or_default();
        if state.version != 0 && state.version != 3 {
            return Err(Error::Invalid("direct_grants_incompatible"));
        }
        state.version = 3;
        Ok(Self {
            identity: Identity::new(seed),
            store,
            state: Mutex::new(state),
        })
    }
    fn save(&self, state: &State) -> Result<()> {
        self.store.write("devices", &serde_json::to_vec(state)?)
    }
    fn commit(&self, state: &mut State, mut next: State) -> Result<()> {
        if next.devices.is_empty() {
            Self::stop_resume(&mut next);
        }
        let startup_changed = state.resume.is_empty() != next.resume.is_empty();
        if startup_changed {
            self.store.startup(!next.resume.is_empty())?;
        }
        if let Err(error) = self.save(&next) {
            if startup_changed {
                self.store.startup(!state.resume.is_empty())?;
            }
            return Err(error);
        }
        // Revoke only after durable storage succeeds. The same lock covers
        // admission, so a concurrent handshake cannot miss this cancellation.
        next.active.retain(|(code, weak)| {
            let Some(stop) = weak.upgrade() else {
                return false;
            };
            if next.devices.get(code) != state.devices.get(code) {
                stop.cancel();
                return false;
            }
            !stop.is_cancelled()
        });
        *state = next;
        Ok(())
    }
    fn stop_resume(state: &mut State) {
        state.resume.clear();
        state.mapping.clear();
    }
    pub fn snapshot(&self) -> Result<DeviceSnapshot> {
        self.expire(now().timestamp())?;
        let state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        Ok(DeviceSnapshot {
            host: self.identity.code.to_string_lossy().into_owned(),
            devices: state.devices.clone(),
            resume: state.resume.clone(),
            mapping: state.mapping.clone(),
        })
    }
    pub fn permits(&self, code: &str, caps: u32, at: i64) -> Result<Option<i64>> {
        if !capabilities_valid(caps) {
            return Err(Error::Invalid("invalid_direct_capabilities"));
        }
        let state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        Ok(state
            .devices
            .get(code)
            .filter(|grant| grant.allows(caps, at))
            .map(|grant| grant.expires))
    }
    pub(super) fn track_grant(
        &self,
        code: &str,
        caps: u32,
        expires: i64,
        stop: &Arc<CancellationToken>,
    ) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let at = now().timestamp();
        if !capabilities_valid(caps)
            || !state
                .devices
                .get(code)
                .is_some_and(|grant| grant.expires == expires && grant.allows(caps, at))
        {
            return Err(Error::Forbidden);
        }
        state.active.retain(|(_, weak)| weak.strong_count() > 0);
        state.active.push((code.to_owned(), Arc::downgrade(stop)));
        Ok(())
    }
    /// Return the expiration of the grant that was durably committed.
    pub fn remember(&self, code: &str, caps: u32, days: u32) -> Result<i64> {
        crypto::fixed::<32>(code)?;
        if !capabilities_valid(caps) || ![1, 7, 30].contains(&days) {
            return Err(Error::Invalid("invalid_direct_grant"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let issued = now().timestamp();
        let mut next = state.clone();
        next.devices.retain(|_, grant| grant.valid(issued));
        if !next.devices.contains_key(code) && next.devices.len() >= 12 {
            return Err(Error::Capacity("direct_device_limit"));
        }
        if next.devices.is_empty() {
            Self::stop_resume(&mut next);
        }
        let expires = issued + i64::from(days) * 86400;
        next.devices.insert(
            code.into(),
            Grant {
                caps,
                issued,
                expires,
            },
        );
        self.commit(&mut state, next)?;
        Ok(expires)
    }
    pub fn revoke(&self, code: &str) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        let at = now().timestamp();
        next.devices
            .retain(|id, grant| id != code && grant.valid(at));
        if state.devices.len() == next.devices.len() {
            return Ok(());
        }
        self.commit(&mut state, next)
    }
    pub fn expire(&self, at: i64) -> Result<bool> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        if state.devices.values().any(|grant| !grant.valid(at))
            || (state.devices.is_empty() && !state.resume.is_empty())
        {
            let mut next = state.clone();
            next.devices.retain(|_, grant| grant.valid(at));
            self.commit(&mut state, next)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub fn resume(&self, address: &str, mapping: &str) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        if address.is_empty() {
            Self::stop_resume(&mut next);
            return self.commit(&mut state, next);
        }
        let at = now().timestamp();
        next.devices.retain(|_, grant| grant.valid(at));
        if next.devices.is_empty() {
            return Err(Error::Forbidden);
        }
        if address == AUTO_ADDRESS {
            if !mapping.is_empty() {
                return Err(Error::Invalid("invalid_direct_mapping"));
            }
        } else {
            invitation(&self.identity, address, 29991, mapping)?;
        }
        next.resume = address.into();
        next.mapping = mapping.into();
        self.commit(&mut state, next)
    }
}
pub fn invitation(identity: &Identity, address: &str, port: u16, mapping: &str) -> Result<String> {
    let mut endpoint = std::net::SocketAddr::new(
        address
            .parse()
            .map_err(|_| Error::Invalid("numeric_direct_address_required"))?,
        port,
    );
    if !direct_ip(endpoint.ip()) {
        return Err(Error::Invalid("numeric_direct_address_required"));
    }
    if !mapping.is_empty() {
        endpoint = mapping_socket(mapping)?;
    }
    if endpoint.port() == 0 {
        return Err(Error::Invalid("invalid_direct_port"));
    }
    Ok(format!(
        "NGD1@{}@{}@{}",
        endpoint.ip(),
        endpoint.port(),
        identity.code.to_str().unwrap_or("")
    ))
}
