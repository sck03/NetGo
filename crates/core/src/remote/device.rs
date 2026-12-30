//! Persistent direct identity and local grants. Site credentials never enter this registry.
use ed25519_dalek::SigningKey;
use netgo_domain::{Error, Result, capabilities_valid, crypto, now};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    sync::{Arc, Mutex},
};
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
        if port == 0 || fields.next().is_some() {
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
#[derive(Clone, Serialize, Deserialize)]
pub struct Grant {
    pub caps: u32,
    pub issued: i64,
    pub expires: i64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    devices: std::collections::BTreeMap<String, Grant>,
    #[serde(default)]
    resume: String,
    #[serde(default)]
    mapping: String,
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
    fn commit(&self, state: &mut State, next: State) -> Result<()> {
        self.store.startup(!next.resume.is_empty())?;
        if let Err(error) = self.save(&next) {
            self.store.startup(!state.resume.is_empty())?;
            return Err(error);
        }
        *state = next;
        Ok(())
    }
    fn stop_resume(state: &mut State) {
        state.resume.clear();
        state.mapping.clear();
    }
    pub fn snapshot(&self) -> Result<Value> {
        self.expire(now().timestamp())?;
        let state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        Ok(
            json!({"host":self.identity.code.to_str().unwrap_or(""),"devices":state.devices,"resume":state.resume,"mapping":state.mapping}),
        )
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
            .filter(|grant| at >= grant.issued && at < grant.expires && caps & !grant.caps == 0)
            .map(|grant| grant.expires))
    }
    pub fn remember(&self, code: &str, caps: u32, days: u32) -> Result<()> {
        crypto::fixed::<32>(code)?;
        if !capabilities_valid(caps) || ![1, 7, 30].contains(&days) {
            return Err(Error::Invalid("invalid_direct_grant"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        if !state.devices.contains_key(code) && state.devices.len() >= 12 {
            return Err(Error::Capacity("direct_device_limit"));
        }
        let mut next = state.clone();
        Self::stop_resume(&mut next);
        let issued = now().timestamp();
        next.devices.insert(
            code.into(),
            Grant {
                caps,
                issued,
                expires: issued + days as i64 * 86400,
            },
        );
        self.commit(&mut state, next)
    }
    pub fn revoke(&self, code: &str) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        next.devices.remove(code);
        Self::stop_resume(&mut next);
        self.commit(&mut state, next)
    }
    pub fn expire(&self, at: i64) -> Result<bool> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        next.devices
            .retain(|_, grant| at >= grant.issued && at < grant.expires);
        if state.devices.len() != next.devices.len() {
            Self::stop_resume(&mut next);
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
        address
            .parse::<std::net::IpAddr>()
            .map_err(|_| Error::Invalid("numeric_direct_address_required"))?;
        if state.devices.is_empty() {
            return Err(Error::Forbidden);
        }
        invitation(&self.identity, address, 29991, mapping)?;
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
    if !mapping.is_empty() {
        let (address, port) = mapping
            .rsplit_once('@')
            .ok_or(Error::Invalid("invalid_direct_mapping"))?;
        endpoint = std::net::SocketAddr::new(
            address
                .parse()
                .map_err(|_| Error::Invalid("invalid_direct_mapping"))?,
            port.parse()
                .map_err(|_| Error::Invalid("invalid_direct_mapping"))?,
        );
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
