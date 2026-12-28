//! Native mobile ABI adapter for the shared Rust client runtime.
pub use netgo_core::remote::ffi::*;
use netgo_core::{
    Client,
    network::{TunFactory, TunSettings},
    vault::Vault,
};
use netgo_domain::{Error, Result, crypto};
use std::{
    ffi::{c_char, c_void},
    path::PathBuf,
    sync::Arc,
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlatformOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub read:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut u8, usize, *mut usize) -> i32>,
    pub write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> i32>,
    pub configure: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> i32>,
    pub protect: Option<unsafe extern "C" fn(*mut c_void, i32) -> i32>,
}
// SAFETY: native hosts keep their platform context alive through successful shutdown.
unsafe impl Send for PlatformOptions {}
unsafe impl Sync for PlatformOptions {}
struct Platform {
    options: PlatformOptions,
}
// iOS permits the containing app to forget a saved login while the tunnel is stopped.
// Only login items live in the shared access group. Device keys stay provider-private.
fn storage_account(scope: &str) -> std::ffi::CString {
    #[cfg(target_os = "ios")]
    if let Some(site) = scope.strip_prefix("remember:") {
        return netgo_core::remote::callbacks::cstring(&format!("login_{site}"));
    }
    netgo_core::remote::callbacks::cstring(&format!("key_{}", crypto::challenge(scope)))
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
#[async_trait::async_trait]
impl TunFactory for Platform {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<tun_rs::AsyncDevice>> {
        #[cfg(unix)]
        {
            let configure = self
                .options
                .configure
                .ok_or(Error::Invalid("native_vpn_required"))?;
            let json = netgo_core::remote::callbacks::cstring(&serde_json::to_string(settings)?);
            let fd = unsafe { configure(self.options.context, json.as_ptr()) };
            if fd < 0 {
                return Err(Error::Invalid("native_vpn_configuration_failed"));
            }
            // SAFETY: native configuration transfers a detached/duplicated TUN descriptor.
            return Ok(Arc::new(unsafe { tun_rs::AsyncDevice::from_fd(fd)? }));
        }
        #[cfg(not(unix))]
        {
            let _ = settings;
            Err(Error::Invalid("native_mobile_platform_required"))
        }
    }
    async fn close(&self, _settings: &TunSettings, _device: &tun_rs::AsyncDevice) -> Result<()> {
        Ok(())
    }
    fn protect_socket(&self, fd: i32) -> Result<()> {
        if let Some(callback) = self.options.protect
            && unsafe { callback(self.options.context, fd) } != 1
        {
            return Err(Error::Invalid("socket_protection_failed"));
        }
        Ok(())
    }
}
pub struct ClientHandle {
    client: Arc<Client>,
}

/// Check a profile without starting a tunnel or modifying the client store.
///
/// # Safety
/// `json` must point to `size` readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_profile_validate(json: *const u8, size: usize) -> i32 {
    if json.is_null() || size > netgo_core::client::MAX_PROFILE {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(json, size) };
    match serde_json::from_slice(bytes) {
        Ok(profile) if netgo_core::client::encode_profile(&profile).is_ok() => 0,
        _ => -1,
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
    let result = (|| -> Result<Arc<Client>> {
        let options = unsafe { platform.as_ref() }.ok_or(Error::Invalid("platform_required"))?;
        if options.abi_version != 1
            || options.struct_size < std::mem::size_of::<PlatformOptions>() as u32
        {
            return Err(Error::Invalid("platform_incompatible"));
        }
        let platform = Arc::new(Platform { options: *options });
        Client::new(
            if root.is_null() {
                return Err(Error::Invalid("invalid_string"));
            } else {
                PathBuf::from(unsafe { netgo_core::remote::callbacks::string(root) }?)
            },
            platform.clone(),
            platform,
        )
    })();
    match result {
        Ok(client) => {
            unsafe { *out = Box::into_raw(Box::new(ClientHandle { client })) };
            0
        }
        Err(_) => -1,
    }
}
/// # Safety
/// Borrow a live client and `size` readable JSON bytes. Provide `capacity` writable
/// output bytes and a separate writable length slot. Keep the optional activity
/// callback and its context valid for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_execute_with_active(
    handle: *mut ClientHandle,
    json: *const u8,
    size: usize,
    active: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    context: *mut c_void,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    if !length.is_null() {
        unsafe { *length = 0 };
    }
    if json.is_null()
        || size > netgo_core::client::MAX_ENVELOPE
        || out.is_null()
        || length.is_null()
    {
        return -1;
    }
    let result = (|| -> Result<serde_json::Value> {
        let client = unsafe { handle.as_ref() }
            .ok_or(Error::Invalid("invalid_client_handle"))?
            .client
            .clone();
        let request = serde_json::from_slice(unsafe { std::slice::from_raw_parts(json, size) })?;
        netgo_core::client::check_request(&request, size)?;
        let Some(active) = active else {
            return netgo_core::runtime().block_on(client.execute(request));
        };
        netgo_core::runtime().block_on(async {
            let future = client.execute(request);
            tokio::pin!(future);
            let mut ticker = tokio::time::interval(std::time::Duration::from_millis(20));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    result = &mut future => return result,
                    _ = ticker.tick() => {
                        if unsafe { active(context) } != 1 { return Err(Error::Cancelled); }
                    }
                }
            }
        })
    })();
    unsafe { write_response(result, out, capacity, length) }
}

unsafe fn write_response(
    result: Result<serde_json::Value>,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    let code = if result.is_ok() { 0 } else { -1 };
    let value = match result {
        Ok(value) => value,
        Err(error) => serde_json::json!({"error":error.to_string()}),
    };
    let Ok(bytes) = serde_json::to_vec(&value) else {
        return -1;
    };
    if bytes.len() > capacity {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
        *length = bytes.len();
    }
    code
}
/// # Safety
/// The handle and buffer requirements of [`ng_client_execute_with_active`] apply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_execute(
    handle: *mut ClientHandle,
    json: *const u8,
    size: usize,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    unsafe {
        ng_client_execute_with_active(
            handle,
            json,
            size,
            None,
            std::ptr::null_mut(),
            out,
            capacity,
            length,
        )
    }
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
/// Keep the client and platform callbacks live until shutdown returns. Do not
/// start new operations while shutting down.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_shutdown(handle: *mut ClientHandle) -> i32 {
    if let Some(handle) = unsafe { handle.as_ref() } {
        handle.client.cancel();
        if netgo_core::runtime()
            .block_on(handle.client.disconnect())
            .is_ok()
        {
            return 0;
        }
    }
    -1
}
/// # Safety
/// Pass null or a uniquely owned client after all concurrent calls have returned.
/// On failure the handle remains owned by the caller and its callbacks must stay live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_client_destroy(handle: *mut ClientHandle) -> i32 {
    if handle.is_null() {
        return 0;
    }
    if unsafe { ng_client_shutdown(handle) } != 0 {
        return -1;
    }
    drop(unsafe { Box::from_raw(handle) });
    0
}
