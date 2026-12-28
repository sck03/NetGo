//! C ABI records used by native mobile/media adapters. All callback buffers are borrowed.
use netgo_domain::{Error, Result};
use serde_json::Value;
use std::ffi::{CStr, CString, c_char, c_void};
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
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClientOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub site_id: *const c_char,
    pub host_id: *const c_char,
    pub capabilities: u32,
    pub context: *mut c_void,
    pub active: Option<Active>,
    pub control: Option<Control>,
    pub sign: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8) -> i32>,
    pub input: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, usize, *mut usize) -> i32>,
    pub format: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> i32>,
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
    pub context: *mut c_void,
    pub active: Option<Active>,
    pub control: Option<Control>,
    pub consent: Option<unsafe extern "C" fn(*mut c_void, *const c_char, u32, *mut i64) -> i32>,
    pub open: Option<unsafe extern "C" fn(*mut c_void, u32, *mut u32, *mut u32, *mut u32) -> i32>,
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
// Only the session engine pairs a callback with its borrowed, live context.
pub(super) fn control(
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
impl ClientOptions {
    pub fn active(&self) -> bool {
        self.active
            .map(|callback| unsafe { callback(self.context) } != 0)
            .unwrap_or(true)
    }
    pub fn status(&self, code: &str) {
        if let Some(callback) = self.status {
            unsafe { callback(self.context, cstring(code).as_ptr()) };
        }
    }
    pub fn event(&self, event: &Value) {
        if let Some(callback) = self.event {
            unsafe { callback(self.context, cstring(&event.to_string()).as_ptr()) };
        }
    }
}
impl HostOptions {
    pub fn active(&self) -> bool {
        self.active
            .map(|callback| unsafe { callback(self.context) } != 0)
            .unwrap_or(true)
    }
    pub fn status(&self, code: &str) {
        if let Some(callback) = self.status {
            unsafe { callback(self.context, cstring(code).as_ptr()) };
        }
    }
}
