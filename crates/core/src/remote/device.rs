//! Persistent direct identity and local grants. Site credentials never enter this registry.
use super::callbacks::cstring;
use ed25519_dalek::SigningKey;
use netgo_domain::{Error, Result, capabilities_valid, crypto, now};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::{CString, c_char, c_void},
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
        let code = cstring(&crypto::encode(key.verifying_key().as_bytes()));
        Arc::new(Self { key, code })
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub read:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut u8, usize, *mut usize) -> i32>,
    pub write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> i32>,
    pub startup: Option<unsafe extern "C" fn(*mut c_void, i32) -> i32>,
}
unsafe impl Send for DeviceOptions {}
unsafe impl Sync for DeviceOptions {}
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
    options: DeviceOptions,
    state: Mutex<State>,
}
impl DeviceOptions {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let callback = self.read.ok_or(Error::Invalid("direct_storage_required"))?;
        let mut buffer = vec![0; 16384];
        let mut length = 0;
        if unsafe {
            callback(
                self.context,
                cstring(name).as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut length,
            )
        } != 0
            || length > buffer.len()
        {
            return Err(Error::Invalid("direct_storage_failed"));
        }
        if length == 0 {
            Ok(None)
        } else {
            buffer.truncate(length);
            Ok(Some(buffer))
        }
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let callback = self
            .write
            .ok_or(Error::Invalid("direct_storage_required"))?;
        if unsafe {
            callback(
                self.context,
                cstring(name).as_ptr(),
                bytes.as_ptr(),
                bytes.len(),
            )
        } != 0
        {
            return Err(Error::Invalid("direct_storage_failed"));
        }
        Ok(())
    }
}
impl Device {
    pub fn new(options: DeviceOptions) -> Result<Self> {
        let seed = match options.read("identity")? {
            Some(bytes) => bytes
                .try_into()
                .map_err(|_| Error::Invalid("direct_identity_corrupt"))?,
            None => {
                let seed = crypto::random_bytes::<32>();
                options.write("identity", &seed)?;
                seed
            }
        };
        let mut state: State = options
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
            options,
            state: Mutex::new(state),
        })
    }
    fn save(&self, state: &State) -> Result<()> {
        self.options.write("devices", &serde_json::to_vec(state)?)
    }
    fn startup(&self, enabled: bool) -> Result<()> {
        match self.options.startup {
            Some(callback)
                if unsafe { callback(self.options.context, i32::from(enabled)) } != 0 =>
            {
                Err(Error::Invalid("direct_startup_failed"))
            }
            None if enabled => Err(Error::Invalid("direct_startup_unavailable")),
            _ => Ok(()),
        }
    }
    fn commit(&self, state: &mut State, next: State) -> Result<()> {
        self.startup(!next.resume.is_empty())?;
        if let Err(error) = self.save(&next) {
            self.startup(!state.resume.is_empty())?;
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
pub fn parse_invitation(value: &str) -> Result<(std::net::SocketAddr, [u8; 32])> {
    let values: Vec<_> = value.split('@').collect();
    if values.len() != 4 || values[0] != "NGD1" {
        return Err(Error::Invalid("invalid_direct_invitation"));
    }
    let address = values[1]
        .parse()
        .map_err(|_| Error::Invalid("numeric_direct_address_required"))?;
    let port = values[2]
        .parse::<u16>()
        .map_err(|_| Error::Invalid("invalid_direct_port"))?;
    if port == 0 {
        return Err(Error::Invalid("invalid_direct_port"));
    }
    Ok((
        std::net::SocketAddr::new(address, port),
        crypto::fixed::<32>(values[3])?,
    ))
}
