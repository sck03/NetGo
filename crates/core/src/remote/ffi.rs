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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_file_name_valid(name: *const c_char, length: usize) -> i32 {
    i32::from(
        unsafe { bytes(name.cast(), length) }
            .ok()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .is_some_and(super::files::valid_name),
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_input_create() -> *mut InputQueue {
    Box::into_raw(Box::new(InputQueue::default()))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_destroy(input: *mut InputQueue) {
    if !input.is_null() {
        drop(unsafe { Box::from_raw(input) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_clear(input: *mut InputQueue) {
    if let Some(input) = unsafe { input.as_ref() } {
        input.clear();
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_input_text_limit() -> usize {
    super::input::TEXT_LIMIT
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_push(
    input: *mut InputQueue,
    json: *const c_char,
    length: usize,
) -> i32 {
    let result = (|| -> Result<()> {
        let input = unsafe { input.as_ref() }.ok_or(Error::Invalid("invalid_input_handle"))?;
        input.push(serde_json::from_slice(unsafe {
            bytes(json.cast(), length)
        }?)?)
    })();
    if result.is_ok() { 0 } else { -1 }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_read(
    input: *mut InputQueue,
    out: *mut c_char,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    if length.is_null() {
        return -1;
    }
    unsafe { *length = 0 };
    if capacity < super::input::BATCH_LIMIT {
        return -1;
    }
    let result = (|| -> Result<Option<Vec<u8>>> {
        let input = unsafe { input.as_ref() }.ok_or(Error::Invalid("invalid_input_handle"))?;
        input
            .take()?
            .map(|value| serde_json::to_vec(&value).map_err(Into::into))
            .transpose()
    })();
    match result {
        Ok(Some(bytes)) => unsafe { output(out, capacity, length, &bytes, false) },
        Ok(None) => 0,
        Err(_) => -1,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_identity_create(
    seed: *const u8,
    size: usize,
) -> *mut IdentityHandle {
    let seed = if seed.is_null() && size == 0 {
        crypto::random_bytes::<32>()
    } else {
        match unsafe { bytes(seed, size) }.and_then(|bytes| {
            bytes
                .try_into()
                .map_err(|_| Error::Invalid("invalid_identity"))
        }) {
            Ok(seed) => seed,
            Err(_) => return std::ptr::null_mut(),
        }
    };
    Box::into_raw(Box::new(IdentityHandle(Identity::new(seed))))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_public_code(identity: *const IdentityHandle) -> *const c_char {
    unsafe { identity.as_ref() }
        .map(|identity| identity.0.code.as_ptr())
        .unwrap_or(std::ptr::null())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_identity_destroy(identity: *mut IdentityHandle) {
    if !identity.is_null() {
        drop(unsafe { Box::from_raw(identity) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_make_invitation(
    identity: *const IdentityHandle,
    address: *const c_char,
    port: u16,
    mapping: *const c_char,
    out: *mut c_char,
    capacity: usize,
) -> i32 {
    let result = (|| -> Result<String> {
        let identity = unsafe { identity.as_ref() }.ok_or(Error::Invalid("invalid_identity"))?;
        super::device::invitation(&identity.0, &unsafe { string(address) }?, port, &unsafe {
            string(mapping)
        }?)
    })();
    match result {
        Ok(value) => unsafe { output(out, capacity, std::ptr::null_mut(), value.as_bytes(), true) },
        Err(_) => -1,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_invitation_address(
    _identity: *const IdentityHandle,
    invitation: *const c_char,
    out: *mut c_char,
    capacity: usize,
) -> i32 {
    match unsafe { string(invitation) }.and_then(|value| super::device::parse_invitation(&value)) {
        Ok((address, _)) => unsafe {
            output(
                out,
                capacity,
                std::ptr::null_mut(),
                address.ip().to_string().as_bytes(),
                true,
            )
        },
        Err(_) => -1,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_create(
    options: *const DeviceOptions,
    out: *mut *mut DeviceHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let Some(options) = (unsafe { options.as_ref() }) else {
        return -1;
    };
    if options.struct_size < std::mem::size_of::<DeviceOptions>() as u32 || options.abi_version != 1
    {
        return -1;
    }
    match Device::new(*options) {
        Ok(device) => {
            let identity = IdentityHandle(device.identity.clone());
            unsafe { *out = Box::into_raw(Box::new(DeviceHandle { device, identity })) };
            0
        }
        Err(_) => -2,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_destroy(device: *mut DeviceHandle) {
    if !device.is_null() {
        drop(unsafe { Box::from_raw(device) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_identity(
    device: *const DeviceHandle,
) -> *const IdentityHandle {
    unsafe { device.as_ref() }
        .map(|device| &device.identity as *const IdentityHandle)
        .unwrap_or(std::ptr::null())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_snapshot(
    device: *mut DeviceHandle,
    out: *mut c_char,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    match unsafe { device.as_ref() }
        .ok_or(Error::Invalid("invalid_device_handle"))
        .and_then(|device| device.device.snapshot())
        .and_then(|value| serde_json::to_vec(&value).map_err(Into::into))
    {
        Ok(value) => unsafe { output(out, capacity, length, &value, false) },
        Err(_) => -2,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_permits_at(
    device: *mut DeviceHandle,
    peer: *const c_char,
    caps: u32,
    at: i64,
    expires: *mut i64,
) -> i32 {
    if !expires.is_null() {
        unsafe { *expires = 0 };
    }
    let result = (|| -> Result<Option<i64>> {
        let device = unsafe { device.as_ref() }.ok_or(Error::Invalid("invalid_device_handle"))?;
        device.device.permits(&unsafe { string(peer) }?, caps, at)
    })();
    match result {
        Ok(Some(value)) => {
            if !expires.is_null() {
                unsafe { *expires = value };
            }
            1
        }
        Ok(None) => 0,
        Err(_) => -2,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_permits(
    device: *mut DeviceHandle,
    peer: *const c_char,
    caps: u32,
    expires: *mut i64,
) -> i32 {
    unsafe {
        ng_direct_device_permits_at(device, peer, caps, netgo_domain::now().timestamp(), expires)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_remember(
    device: *mut DeviceHandle,
    peer: *const c_char,
    caps: u32,
    days: u32,
) -> i32 {
    let result = (|| -> Result<()> {
        let device = unsafe { device.as_ref() }.ok_or(Error::Invalid("invalid_device_handle"))?;
        device
            .device
            .remember(&unsafe { string(peer) }?, caps, days)
    })();
    if result.is_ok() { 0 } else { -2 }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_revoke(
    device: *mut DeviceHandle,
    peer: *const c_char,
) -> i32 {
    let result = (|| -> Result<()> {
        let device = unsafe { device.as_ref() }.ok_or(Error::Invalid("invalid_device_handle"))?;
        device.device.revoke(&unsafe { string(peer) }?)
    })();
    if result.is_ok() { 0 } else { -2 }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_expire_at(device: *mut DeviceHandle, at: i64) -> i32 {
    match unsafe { device.as_ref() }
        .ok_or(Error::Invalid("invalid_device_handle"))
        .and_then(|d| d.device.expire(at))
    {
        Ok(changed) => i32::from(changed),
        Err(_) => -2,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_expire(device: *mut DeviceHandle) -> i32 {
    unsafe { ng_direct_device_expire_at(device, netgo_domain::now().timestamp()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_set_resume(
    device: *mut DeviceHandle,
    address: *const c_char,
    mapping: *const c_char,
) -> i32 {
    let result = (|| -> Result<()> {
        let device = unsafe { device.as_ref() }.ok_or(Error::Invalid("invalid_device_handle"))?;
        device
            .device
            .resume(&unsafe { string(address) }?, &unsafe { string(mapping) }?)
    })();
    if result.is_ok() { 0 } else { -2 }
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_create(
    options: *const ClientOptions,
    out: *mut *mut ViewerHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let result = (|| -> Result<Arc<Viewer>> {
        let options = unsafe { client_options(options) }?;
        Viewer::new(
            options,
            ViewerMode::Site {
                site: unsafe { string(options.site_id) }?,
                host: unsafe { string(options.host_id) }?,
            },
        )
    })();
    match result {
        Ok(viewer) => {
            unsafe { *out = Box::into_raw(Box::new(ViewerHandle(viewer))) };
            0
        }
        Err(_) => -1,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_client_create(
    options: *const ClientOptions,
    identity: *const IdentityHandle,
    invitation: *const c_char,
    out: *mut *mut ViewerHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let result = (|| -> Result<Arc<Viewer>> {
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
    })();
    match result {
        Ok(viewer) => {
            unsafe { *out = Box::into_raw(Box::new(ViewerHandle(viewer))) };
            0
        }
        Err(_) => -1,
    }
}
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_cancel(viewer: *mut ViewerHandle) {
    if let Some(viewer) = unsafe { viewer.as_ref() } {
        viewer.0.stop.cancel();
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_client_destroy(viewer: *mut ViewerHandle) {
    if !viewer.is_null() {
        drop(unsafe { Box::from_raw(viewer) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_create(
    options: *const HostOptions,
    out: *mut *mut HostHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let result = (|| -> Result<Arc<Host>> {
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
    })();
    match result {
        Ok(host) => {
            unsafe { *out = Box::into_raw(Box::new(HostHandle(host))) };
            0
        }
        Err(_) => -1,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_host_create_selective(
    options: *const HostOptions,
    identity: *const IdentityHandle,
    address: *const c_char,
    port: u16,
    select: Option<unsafe extern "C" fn(*mut c_void, *const c_char, u32, *mut i64) -> u32>,
    out: *mut *mut HostHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let result = (|| -> Result<Arc<Host>> {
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
    })();
    match result {
        Ok(host) => {
            unsafe { *out = Box::into_raw(Box::new(HostHandle(host))) };
            0
        }
        Err(_) => -1,
    }
}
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_cancel(host: *mut HostHandle) {
    if let Some(host) = unsafe { host.as_ref() } {
        host.0.stop.cancel();
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_host_destroy(host: *mut HostHandle) {
    if !host.is_null() {
        drop(unsafe { Box::from_raw(host) });
    }
}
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
