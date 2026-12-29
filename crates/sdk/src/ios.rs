//! NetworkExtension callbacks borrow Swift objects until destroy succeeds.
use crate::mobile::{execute, response, storage_account};
use netgo_core::{
    Client,
    network::{AsyncDevice, MAX_DATAGRAM_BYTES, TunFactory, TunSettings},
    vault::Vault,
};
use netgo_domain::{Error, Result};
use std::{
    ffi::{c_char, c_void},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};
use zeroize::Zeroizing;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlatformOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub read:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut u8, usize, *mut usize) -> i32>,
    pub write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> i32>,
    pub configure: Option<unsafe extern "C" fn(*mut c_void, *const c_char, u64) -> i32>,
    pub write_packet: Option<unsafe extern "C" fn(*mut c_void, u64, *const u8, usize) -> i32>,
}
// SAFETY: native hosts keep their platform context alive through successful shutdown.
unsafe impl Send for PlatformOptions {}
unsafe impl Sync for PlatformOptions {}
struct Platform {
    options: PlatformOptions,
    current: Mutex<(u64, Weak<AsyncDevice>)>,
}

impl Vault for Platform {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        let name = storage_account(scope);
        let callback = self
            .options
            .read
            .ok_or(Error::Invalid("platform_storage_required"))?;
        let mut buffer = vec![0; 65_536];
        let mut length = 0;
        if unsafe {
            callback(
                self.options.context,
                name.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut length,
            )
        } != 0
            || length > buffer.len()
        {
            return Err(Error::Invalid("platform_storage_failed"));
        }
        if length == 0 {
            Ok(None)
        } else {
            buffer.truncate(length);
            Ok(Some(buffer))
        }
    }
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()> {
        let callback = self
            .options
            .write
            .ok_or(Error::Invalid("platform_storage_required"))?;
        let name = storage_account(scope);
        if unsafe {
            callback(
                self.options.context,
                name.as_ptr(),
                bytes.as_ptr(),
                bytes.len(),
            )
        } != 0
        {
            return Err(Error::Invalid("platform_storage_failed"));
        }
        Ok(())
    }
}
impl PlatformOptions {
    fn write_packet(self, generation: u64, bytes: &[u8]) -> bool {
        self.write_packet.is_some_and(|write| unsafe {
            write(self.context, generation, bytes.as_ptr(), bytes.len()) == 0
        })
    }
}

#[async_trait::async_trait]
impl TunFactory for Platform {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        let options = self.options;
        let configure = options
            .configure
            .ok_or(Error::Invalid("native_vpn_required"))?;
        let json = netgo_core::remote::callbacks::cstring(&serde_json::to_string(settings)?);
        let (generation, device) = {
            let mut current = self.current.lock().map_err(|_| Error::Cancelled)?;
            let generation = current.0.checked_add(1).ok_or(Error::Cancelled)?;
            let device = Arc::new(AsyncDevice::new(move |packet| {
                options.write_packet(generation, packet)
            }));
            *current = (generation, Arc::downgrade(&device));
            (generation, device)
        };
        // The OS may start feeding the ring immediately from this callback.
        if unsafe { configure(options.context, json.as_ptr(), generation) } != 0 {
            return Err(Error::Invalid("native_vpn_configuration_failed"));
        }
        Ok(device)
    }
    async fn close(&self, _: &TunSettings, device: &AsyncDevice) -> Result<()> {
        let mut current = self.current.lock().map_err(|_| Error::Cancelled)?;
        if std::ptr::eq(current.1.as_ptr(), device) {
            current.1 = Weak::new();
        }
        Ok(())
    }
}

pub struct ClientHandle {
    client: Arc<Client>,
    platform: Arc<Platform>,
}

/// # Safety
/// Borrow a live handle and one readable packet for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_deliver_packet(
    handle: *mut ClientHandle,
    generation: u64,
    data: *const u8,
    size: usize,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_ref() }) else {
        return -1;
    };
    if data.is_null() || size > MAX_DATAGRAM_BYTES {
        return -1;
    }
    let device = handle
        .platform
        .current
        .lock()
        .ok()
        .filter(|current| generation == current.0)
        .and_then(|current| current.1.upgrade());
    let Some(device) = device else { return -1 };
    match device.offer(unsafe { std::slice::from_raw_parts(data, size) }) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(_) => -1,
    }
}

/// # Safety
/// Provide a NUL-terminated root, valid platform record and writable handle slot.
/// Keep platform callbacks and their context alive until successful destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_create(
    root: *const c_char,
    platform: *const PlatformOptions,
    out: *mut *mut ClientHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let result = (|| -> Result<ClientHandle> {
        let options = unsafe { netgo_core::remote::callbacks::copy_options(platform, 2) }
            .filter(|v| {
                v.write_packet.is_some()
                    && v.configure.is_some()
                    && v.read.is_some()
                    && v.write.is_some()
            })
            .ok_or(Error::Invalid("platform_incompatible"))?;
        let platform = Arc::new(Platform {
            options,
            current: Mutex::new((0, Weak::new())),
        });
        let client = Client::new(
            if root.is_null() {
                return Err(Error::Invalid("invalid_string"));
            } else {
                PathBuf::from(unsafe { netgo_core::remote::callbacks::string(root) }?)
            },
            platform.clone(),
            platform.clone(),
        )?;
        Ok(ClientHandle { client, platform })
    })();
    match result {
        Ok(handle) => {
            unsafe { *out = Box::into_raw(Box::new(handle)) };
            0
        }
        Err(_) => -1,
    }
}

/// # Safety
/// Borrow a live handle, input, callbacks and context for this synchronous call.
/// The reply must be copied before the callback returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_request(
    handle: *mut ClientHandle,
    json: *const u8,
    size: usize,
    active: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    context: *mut c_void,
    reply: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize)>,
) -> i32 {
    let (Some(handle), Some(reply)) = (unsafe { handle.as_ref() }, reply) else {
        return -1;
    };
    if json.is_null() || size > netgo_core::client::MAX_ENVELOPE {
        return -1;
    }
    let input = unsafe { std::slice::from_raw_parts(json, size) };
    let check = || active.is_none_or(|callback| unsafe { callback(context) == 1 });
    let result = execute(
        &handle.client,
        input,
        active.map(|_| &check as &dyn Fn() -> bool),
    );
    let code = if result.is_ok() { 0 } else { -1 };
    let bytes = Zeroizing::new(response(result).to_string());
    unsafe {
        reply(context, bytes.as_ptr(), bytes.len());
    }
    code
}

/// # Safety
/// A non-null client must remain live for this call. Cancellation does not join it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_cancel(handle: *mut ClientHandle) {
    if let Some(handle) = unsafe { handle.as_ref() } {
        handle.client.cancel();
    }
}
/// # Safety
/// Pass null or a uniquely owned client after all concurrent calls have returned.
/// On failure the handle remains owned by the caller and its callbacks must stay live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_destroy(handle: *mut ClientHandle) -> i32 {
    if handle.is_null() {
        return 0;
    }
    let client = &unsafe { &*handle }.client;
    client.cancel();
    if netgo_core::runtime().block_on(client.disconnect()).is_err() {
        return -1;
    }
    drop(unsafe { Box::from_raw(handle) });
    0
}
