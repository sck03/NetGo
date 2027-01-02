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

mod password;
pub use password::{MAX_ACCESS_PASSWORD_BYTES, validate_access_password};
use password::{PasswordGrant, Throttle};

const STATE_VERSION: u32 = 4;
const MAX_TRUSTED: usize = 12;
pub const TRUST_DAYS: [u32; 3] = [1, 7, 30];
const SECONDS_PER_DAY: i64 = 86_400;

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
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub caps: u32,
    pub issued: i64,
    pub expires: i64,
}
impl Grant {
    fn well_formed(&self) -> bool {
        self.issued > 0
            && capabilities_valid(self.caps)
            && TRUST_DAYS.into_iter().any(|days| {
                self.expires.checked_sub(self.issued) == Some(i64::from(days) * SECONDS_PER_DAY)
            })
    }
    fn valid(&self, at: i64) -> bool {
        self.issued <= at && at < self.expires && self.well_formed()
    }
    fn allows(&self, caps: u32, at: i64) -> bool {
        self.valid(at) && caps & !self.caps == 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeviceSnapshot {
    pub host: String,
    pub devices: BTreeMap<String, Grant>,
    pub password_caps: Option<u32>,
    pub last_access: Option<DirectAccess>,
    pub resume: String,
    pub mapping: String,
}

impl DeviceSnapshot {
    pub fn unattended(&self) -> bool {
        self.password_caps.is_some() || !self.devices.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectApproval {
    Manual,
    Trusted,
    Password,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectAccess {
    pub peer: String,
    pub approval: DirectApproval,
    pub caps: u32,
    pub at: i64,
}

#[derive(Clone)]
enum Binding {
    Trusted(String),
    Password,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    devices: BTreeMap<String, Grant>,
    password: Option<PasswordGrant>,
    last_access: Option<DirectAccess>,
    resume: String,
    mapping: String,
    #[serde(skip)]
    throttle: Throttle,
    // A session must never extend the life of a grant (or vice versa).
    #[serde(skip)]
    active: Vec<(Binding, Weak<CancellationToken>)>,
}

impl State {
    fn unattended(&self) -> bool {
        self.password.is_some() || !self.devices.is_empty()
    }

    fn load(bytes: Option<Vec<u8>>) -> Result<Self> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                version: STATE_VERSION,
                ..Self::default()
            });
        };
        let invalid = || Error::Invalid("direct_grants_incompatible");
        let state: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if state.version != STATE_VERSION
            || state.devices.len() > MAX_TRUSTED
            || state
                .devices
                .iter()
                .any(|(code, grant)| crypto::fixed::<32>(code).is_err() || !grant.well_formed())
            || state.last_access.as_ref().is_some_and(|access| {
                access.at <= 0
                    || crypto::fixed::<32>(&access.peer).is_err()
                    || !capabilities_valid(access.caps)
            })
            || validate_resume(&state.resume, &state.mapping).is_err()
            || state.password.as_ref().is_some_and(|grant| !grant.valid())
        {
            return Err(invalid());
        }
        Ok(state)
    }

    // Expired grants cannot cause a new authorization to silently re-enable startup.
    fn prune(&mut self, at: i64) {
        self.devices.retain(|_, grant| grant.valid(at));
        if !self.unattended() {
            self.stop_resume();
        }
    }

    fn stop_resume(&mut self) {
        self.resume.clear();
        self.mapping.clear();
    }

    fn track(&mut self, binding: Binding, stop: &Arc<CancellationToken>) {
        self.active.retain(|(_, weak)| weak.strong_count() > 0);
        self.active.push((binding, Arc::downgrade(stop)));
    }
}
pub struct Device {
    pub identity: Arc<Identity>,
    store: Arc<dyn DeviceStore>,
    state: Mutex<State>,
}
impl Device {
    pub fn new(store: Arc<dyn DeviceStore>) -> Result<Self> {
        let saved = store.read("devices")?;
        let has_record = saved.is_some();
        let state = State::load(saved)?;
        let seed = match store.read("identity")? {
            Some(bytes) => bytes
                .try_into()
                .map_err(|_| Error::Invalid("direct_identity_corrupt"))?,
            None if has_record => return Err(Error::Invalid("direct_identity_corrupt")),
            None => {
                let seed = crypto::random_bytes::<32>();
                store.write("identity", &seed)?;
                seed
            }
        };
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
        if !next.unattended() {
            next.stop_resume();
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
        next.active.retain(|(binding, weak)| {
            let Some(stop) = weak.upgrade() else {
                return false;
            };
            let changed = match binding {
                Binding::Trusted(code) => next.devices.get(code) != state.devices.get(code),
                Binding::Password => next.password != state.password,
            };
            if changed {
                stop.cancel();
                return false;
            }
            !stop.is_cancelled()
        });
        *state = next;
        Ok(())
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
            password_caps: state.password.as_ref().map(|grant| grant.caps),
            last_access: state.last_access.clone(),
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
        state.track(Binding::Trusted(code.to_owned()), stop);
        Ok(())
    }
    pub(super) fn record_access(
        &self,
        peer: String,
        approval: DirectApproval,
        caps: u32,
    ) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        next.last_access = Some(DirectAccess {
            peer,
            approval,
            caps,
            at: now().timestamp(),
        });
        self.commit(&mut state, next)
    }
    /// Return the expiration of the grant that was durably committed.
    pub fn remember(&self, code: &str, caps: u32, days: u32) -> Result<i64> {
        crypto::fixed::<32>(code)?;
        if !capabilities_valid(caps) || !TRUST_DAYS.contains(&days) {
            return Err(Error::Invalid("invalid_direct_grant"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let issued = now().timestamp();
        let mut next = state.clone();
        next.prune(issued);
        if !next.devices.contains_key(code) && next.devices.len() >= MAX_TRUSTED {
            return Err(Error::Capacity("direct_device_limit"));
        }
        let expires = issued + i64::from(days) * SECONDS_PER_DAY;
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
    /// Editing can only narrow an existing grant. Renewing is always explicit.
    pub fn edit_grant(&self, code: &str, caps: u32, renew_days: Option<u32>) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let at = now().timestamp();
        let mut next = state.clone();
        let grant = next
            .devices
            .get_mut(code)
            .filter(|g| g.allows(caps, at))
            .ok_or(Error::Forbidden)?;
        if !capabilities_valid(caps) || renew_days.is_some_and(|d| !TRUST_DAYS.contains(&d)) {
            return Err(Error::Invalid("invalid_direct_grant"));
        }
        grant.caps = caps;
        if let Some(days) = renew_days {
            grant.issued = at;
            grant.expires = at + i64::from(days) * SECONDS_PER_DAY;
        }
        self.commit(&mut state, next)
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
            || (!state.unattended() && !state.resume.is_empty())
        {
            let mut next = state.clone();
            next.devices.retain(|_, grant| grant.valid(at));
            self.commit(&mut state, next)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub fn resume(&self, address: &str, mapping: &str) -> Result<()> {
        validate_resume(address, mapping)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        if address.is_empty() {
            next.stop_resume();
            return self.commit(&mut state, next);
        }
        let at = now().timestamp();
        next.devices.retain(|_, grant| grant.valid(at));
        if !next.unattended() {
            return Err(Error::Forbidden);
        }
        next.resume = address.into();
        next.mapping = mapping.into();
        self.commit(&mut state, next)
    }
}
fn validate_resume(address: &str, mapping: &str) -> Result<()> {
    if address.is_empty() || address == AUTO_ADDRESS {
        if !mapping.is_empty() {
            return Err(Error::Invalid("invalid_direct_mapping"));
        }
        return Ok(());
    }
    direct_endpoint(address, 29991, mapping).map(|_| ())
}

fn direct_endpoint(address: &str, port: u16, mapping: &str) -> Result<std::net::SocketAddr> {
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
    Ok(endpoint)
}

pub fn invitation(identity: &Identity, address: &str, port: u16, mapping: &str) -> Result<String> {
    let endpoint = direct_endpoint(address, port, mapping)?;
    Ok(format!(
        "NGD1@{}@{}@{}",
        endpoint.ip(),
        endpoint.port(),
        identity.code.to_str().unwrap_or("")
    ))
}
