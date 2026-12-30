//! Native SDK records. Rust frontends use the safe core traits directly.
mod adapter;
mod device;
pub use device::DeviceOptions;
use netgo_domain::{Error, Result};
use serde_json::Value;
use std::ffi::{CStr, CString, c_char, c_void};
pub const CLIENT_ABI: u32 = 5;
pub const HOST_ABI: u32 = 7;
pub const DEVICE_ABI: u32 = 1;
pub type Active = unsafe extern "C" fn(*mut c_void) -> i32;
pub type Control = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_char,
    usize,
    *mut usize,
) -> i32;
/// Check the common C prefix before accessing any trailing callback fields.
///
/// # Safety
/// Pass null or a C options record starting with a truthful u32 byte size
/// and ABI version. A matching record must be valid and aligned for T.
pub unsafe fn copy_options<T: Copy>(record: *const T, abi: u32) -> Option<T> {
    if record.is_null() {
        return None;
    }
    let header = record.cast::<u32>();
    // SAFETY: the size precedes the version, even on short records.
    unsafe {
        if (header.read() as usize) < std::mem::size_of::<T>().max(8) || header.add(1).read() != abi
        {
            return None;
        }
        Some(record.read())
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClientOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub site_id: *const c_char,
    pub host_id: *const c_char,
    pub capabilities: u32,
    pub supports_av1: u32,
    pub context: *mut c_void,
    pub active: Option<Active>,
    pub control: Option<Control>,
    pub sign: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8) -> i32>,
    pub input: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, usize, *mut usize) -> i32>,
    pub format: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32) -> i32>,
    pub video: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, i64) -> i32>,
    pub audio: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32>,
    pub status: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub event: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub tick: Option<unsafe extern "C" fn(*mut c_void)>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub site_id: *const c_char,
    pub name: *const c_char,
    pub platform: *const c_char,
    pub exchange_directory: *const c_char,
    pub capabilities: u32,
    pub unattended: u32,
    pub prefer_av1: u32,
    pub context: *mut c_void,
    pub active: Option<Active>,
    pub control: Option<Control>,
    pub consent:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, u32, u32, *mut i64) -> u32>,
    pub open:
        Option<unsafe extern "C" fn(*mut c_void, u32, u32, *mut u32, *mut u32, *mut u32) -> i32>,
    pub poll:
        Option<unsafe extern "C" fn(*mut c_void, *mut u32, *mut u8, usize, *mut usize) -> i32>,
    pub input: Option<
        unsafe extern "C" fn(*mut c_void, *const c_char, usize, Option<Active>, *mut c_void) -> i32,
    >,
    pub close: Option<unsafe extern "C" fn(*mut c_void)>,
    pub clipboard: Option<
        unsafe extern "C" fn(
            *mut c_void,
            i32,
            *const c_char,
            usize,
            *mut c_char,
            usize,
            *mut usize,
            Option<Active>,
            *mut c_void,
        ) -> i32,
    >,
    pub status: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub request_keyframe: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
}
// SAFETY: the C contract requires contexts to outlive run and callbacks to be thread-safe.
unsafe impl Send for ClientOptions {}
unsafe impl Sync for ClientOptions {}
unsafe impl Send for HostOptions {}
unsafe impl Sync for HostOptions {}
/// # Safety
/// Non-null pointers must refer to a live, NUL-terminated byte string.
pub unsafe fn string(pointer: *const c_char) -> Result<String> {
    if pointer.is_null() {
        return Ok(String::new());
    }
    let value = unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .map_err(|_| Error::Invalid("invalid_utf8"))?;
    if value.len() > 65536 {
        return Err(Error::Invalid("string_too_large"));
    }
    Ok(value.into())
}
pub fn cstring(value: &str) -> CString {
    CString::new(value).unwrap_or_else(|_| CString::new("invalid_text").expect("literal"))
}
fn control(
    callback: Option<Control>,
    context: *mut c_void,
    method: &str,
    path: &str,
    body: Option<Value>,
    key: &str,
) -> Result<Value> {
    let callback = callback.ok_or(Error::Unavailable("remote_site_disconnected"))?;
    let method = cstring(method);
    let path = cstring(path);
    let body = cstring(&body.map(|v| v.to_string()).unwrap_or_default());
    let key = cstring(key);
    let mut bytes = vec![0; 1_048_576];
    let mut length = 0;
    let result = tokio::task::block_in_place(|| unsafe {
        callback(
            context,
            method.as_ptr(),
            path.as_ptr(),
            body.as_ptr(),
            key.as_ptr(),
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut length,
        )
    });
    if length > bytes.len() {
        return Err(Error::Unavailable("remote_control_failed"));
    }
    let value: Value = serde_json::from_slice(&bytes[..length])
        .map_err(|_| Error::Unavailable("remote_control_failed"))?;
    if result != 0 || value["error"].is_string() {
        return Err(Error::remote(
            value["error"].as_str().unwrap_or("remote_control_failed"),
        ));
    }
    Ok(value)
}
