//! Opaque native ABI. Callers cancel and join run before destroying callback contexts.
use super::{
    callbacks::{ClientOptions, HostOptions, string},
    device::{Device, DeviceOptions, Identity},
    engine::{Host, HostMode, Viewer, ViewerMode},
    input::InputQueue,
};
use netgo_domain::{CAP_VIEW, Error, Result, capabilities_valid, crypto};
use std::{
    ffi::{c_char, c_void},
    sync::Arc,
};
mod direct;
mod inputs;
pub use direct::*;
pub use inputs::*;

pub struct IdentityHandle(pub Arc<Identity>);
pub struct DeviceHandle {
    device: Device,
    identity: IdentityHandle,
}
pub struct ViewerHandle(pub Arc<Viewer>);
pub struct HostHandle(pub Arc<Host>);
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_monotonic_ms() -> u64 {
    netgo_platform::clock::millis()
}
unsafe fn bytes<'a>(pointer: *const u8, length: usize) -> Result<&'a [u8]> {
    if length > 65_536 || pointer.is_null() {
        return Err(Error::Invalid("invalid_buffer"));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer, length) })
}
// The caller owns one Box after success. On any error the out pointer stays null.
unsafe fn create_handle<T>(out: *mut *mut T, make: impl FnOnce() -> Result<T>) -> i32 {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    *out = std::ptr::null_mut();
    match make() {
        Ok(handle) => {
            *out = Box::into_raw(Box::new(handle));
            0
        }
        Err(_) => -1,
    }
}

unsafe fn destroy<T>(handle: *mut T) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

unsafe fn output(
    pointer: *mut c_char,
    capacity: usize,
    length: *mut usize,
    value: &[u8],
    nul: bool,
) -> i32 {
    if !length.is_null() {
        unsafe { *length = 0 };
    }
    if pointer.is_null() || value.len() + usize::from(nul) > capacity {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), pointer.cast(), value.len());
        if nul {
            *pointer.add(value.len()) = 0;
        }
        if !length.is_null() {
            *length = value.len();
        }
    }
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_capabilities_valid(caps: u32) -> i32 {
    i32::from(capabilities_valid(caps))
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_capabilities_view_only(caps: u32) -> i32 {
    i32::from(caps == CAP_VIEW)
}
/// # Safety
/// `name` must be readable for `length` bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_file_name_valid(name: *const c_char, length: usize) -> i32 {
    i32::from(
        unsafe { bytes(name.cast(), length) }
            .ok()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .is_some_and(super::files::valid_name),
    )
}
unsafe fn client_options(pointer: *const ClientOptions) -> Result<ClientOptions> {
    let options = unsafe { pointer.as_ref() }.ok_or(Error::Invalid("invalid_options"))?;
    if options.struct_size < std::mem::size_of::<ClientOptions>() as u32 || options.abi_version != 4
    {
        return Err(Error::Invalid("invalid_options"));
    }
    Ok(*options)
}
unsafe fn host_options(pointer: *const HostOptions) -> Result<HostOptions> {
    let options = unsafe { pointer.as_ref() }.ok_or(Error::Invalid("invalid_options"))?;
    if options.struct_size < std::mem::size_of::<HostOptions>() as u32 || options.abi_version != 5 {
        return Err(Error::Invalid("invalid_options"));
    }
    Ok(*options)
}
/// # Safety
/// Pass a valid client options record with NUL-terminated strings and writable `out`.
/// Callbacks and their context must stay valid until the viewer has stopped and joined.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_create(
    options: *const ClientOptions,
    out: *mut *mut ViewerHandle,
) -> i32 {
    let create = || -> Result<Arc<Viewer>> {
        let options = unsafe { client_options(options) }?;
        Viewer::new(
            options,
            ViewerMode::Site {
                site: unsafe { string(options.site_id) }?,
                host: unsafe { string(options.host_id) }?,
            },
        )
    };
    unsafe { create_handle(out, || create().map(ViewerHandle)) }
}
/// # Safety
/// As for [`ng_remote_client_create`]. Keep `identity` live and `invitation`
/// NUL-terminated until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_client_create(
    options: *const ClientOptions,
    identity: *const IdentityHandle,
    invitation: *const c_char,
    out: *mut *mut ViewerHandle,
) -> i32 {
    let create = || -> Result<Arc<Viewer>> {
        let options = unsafe { client_options(options) }?;
        let identity = unsafe { identity.as_ref() }.ok_or(Error::Invalid("invalid_identity"))?;
        let (endpoint, key) = super::device::parse_invitation(&unsafe { string(invitation) }?)?;
        Viewer::new(
            options,
            ViewerMode::Direct {
                identity: identity.0.clone(),
                endpoint,
                key,
            },
        )
    };
    unsafe { create_handle(out, || create().map(ViewerHandle)) }
}
/// # Safety
/// Run once per live viewer. Keep the handle and its callbacks live until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_run(viewer: *mut ViewerHandle) -> i32 {
    let Some(viewer) = (unsafe { viewer.as_ref() }) else {
        return -1;
    };
    if crate::runtime().block_on(viewer.0.run()).is_ok() {
        0
    } else {
        -2
    }
}
/// # Safety
/// Keep the viewer live and `json` readable for `size` bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_command(
    viewer: *mut ViewerHandle,
    json: *const c_char,
    size: usize,
) -> i32 {
    let result = (|| -> Result<()> {
        let viewer = unsafe { viewer.as_ref() }.ok_or(Error::Invalid("invalid_viewer_handle"))?;
        viewer.0.command(serde_json::from_slice(unsafe {
            bytes(json.cast(), size)
        }?)?)
    })();
    if result.is_ok() { 0 } else { -1 }
}
/// # Safety
/// A non-null viewer must remain live during cancellation. Join before destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_cancel(viewer: *mut ViewerHandle) {
    if let Some(viewer) = unsafe { viewer.as_ref() } {
        viewer.0.stop.cancel();
    }
}
/// # Safety
/// Pass null or the unique owned viewer after all runs and commands have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_destroy(viewer: *mut ViewerHandle) {
    unsafe { destroy(viewer) };
}
/// # Safety
/// Pass a valid host options record with NUL-terminated strings and writable `out`.
/// Callbacks and their context must stay valid until the host has stopped and joined.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_create(
    options: *const HostOptions,
    out: *mut *mut HostHandle,
) -> i32 {
    let create = || -> Result<Arc<Host>> {
        let options = unsafe { host_options(options) }?;
        Host::new(
            options,
            HostMode::Site {
                select: None,
                site: unsafe { string(options.site_id) }?,
                name: unsafe { string(options.name) }?,
                platform: unsafe { string(options.platform) }?,
            },
            unsafe { string(options.exchange_directory) }?,
        )
    };
    unsafe { create_handle(out, || create().map(HostHandle)) }
}
/// # Safety
/// As for [`ng_remote_host_create`]. Borrow a live identity and NUL-terminated
/// address during creation. The selection callback must outlive the host run.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_host_create_selective(
    options: *const HostOptions,
    identity: *const IdentityHandle,
    address: *const c_char,
    port: u16,
    select: Option<unsafe extern "C" fn(*mut c_void, *const c_char, u32, *mut i64) -> u32>,
    out: *mut *mut HostHandle,
) -> i32 {
    let create = || -> Result<Arc<Host>> {
        let options = unsafe { host_options(options) }?;
        if options.unattended != 0 {
            return Err(Error::Invalid("direct_requires_local_grant"));
        }
        let identity = unsafe { identity.as_ref() }.ok_or(Error::Invalid("invalid_identity"))?;
        let ip = unsafe { string(address) }?
            .parse()
            .map_err(|_| Error::Invalid("invalid_direct_address"))?;
        if port == 0 {
            return Err(Error::Invalid("invalid_direct_port"));
        }
        Host::new(
            options,
            HostMode::Direct {
                identity: identity.0.clone(),
                endpoint: std::net::SocketAddr::new(ip, port),
                select,
            },
            unsafe { string(options.exchange_directory) }?,
        )
    };
    unsafe { create_handle(out, || create().map(HostHandle)) }
}
/// # Safety
/// As for [`ng_remote_host_create`]. Keep `identity` live and `address`
/// NUL-terminated during creation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_host_create(
    options: *const HostOptions,
    identity: *const IdentityHandle,
    address: *const c_char,
    port: u16,
    out: *mut *mut HostHandle,
) -> i32 {
    unsafe { ng_direct_host_create_selective(options, identity, address, port, None, out) }
}
/// # Safety
/// Run once per live host. Keep its handle and callback context live until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_run(host: *mut HostHandle) -> i32 {
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    if crate::runtime().block_on(host.0.run()).is_ok() {
        0
    } else {
        -2
    }
}
/// # Safety
/// A non-null host must remain live during cancellation. Join before destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_cancel(host: *mut HostHandle) {
    if let Some(host) = unsafe { host.as_ref() } {
        host.0.stop.cancel();
    }
}
/// # Safety
/// Pass null or the unique owned host after all host calls have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_destroy(host: *mut HostHandle) {
    unsafe { destroy(host) };
}
/// # Safety
/// Provide readable NUL-terminated method and path strings for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_control_cleanup_timeout(
    method: *const c_char,
    path: *const c_char,
    _body: *const c_char,
) -> i32 {
    let method = unsafe { string(method) }.unwrap_or_default();
    let path = unsafe { string(path) }.unwrap_or_default();
    if method == "DELETE" && path.starts_with("/netgo/v3/remote/sessions/") {
        3000
    } else {
        0
    }
}
