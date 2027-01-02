//! Direct invitations, local identity and trusted device grants.
use super::*;
use crate::remote::device;
/// # Safety
/// Provide `size` readable seed bytes or null and zero to generate a new identity.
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
/// # Safety
/// Borrow a live identity. Its returned string must never be freed or used after it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_public_code(identity: *const IdentityHandle) -> *const c_char {
    unsafe { identity.as_ref() }
        .map(|identity| identity.0.code.as_ptr())
        .unwrap_or(std::ptr::null())
}
/// # Safety
/// Pass null or the unique owned result of [`ng_direct_identity_create`],
/// never an identity borrowed from a device. End all outstanding borrows first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_identity_destroy(identity: *mut IdentityHandle) {
    unsafe { destroy(identity) };
}
/// # Safety
/// Borrow a live identity and NUL-terminated address and mapping. Provide
/// `capacity` writable bytes in `out` separate from the inputs.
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
        device::invitation(&identity.0, &unsafe { string(address) }?, port, &unsafe {
            string(mapping)
        }?)
    })();
    match result {
        Ok(value) => unsafe { output(out, capacity, std::ptr::null_mut(), value.as_bytes(), true) },
        Err(_) => -1,
    }
}
/// # Safety
/// Provide a live local identity, a NUL-terminated invitation and a separate writable `out` of `capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_invitation_address(
    identity: *const IdentityHandle,
    invitation: *const c_char,
    out: *mut c_char,
    capacity: usize,
) -> i32 {
    let Some(identity) = (unsafe { identity.as_ref() }) else {
        return -1;
    };
    match unsafe { string(invitation) }.and_then(|value| identity.0.destination(&value)) {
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
/// # Safety
/// Provide a valid options record and writable `out`. Callbacks must be thread-safe;
/// keep them and their context valid for the resulting device lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_create(
    options: *const DeviceOptions,
    out: *mut *mut DeviceHandle,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe { *out = std::ptr::null_mut() };
    let Some(options) = (unsafe { copy_options(options, DEVICE_ABI) }) else {
        return -1;
    };
    match unsafe { options.adapter() }.and_then(Device::new) {
        Ok(device) => {
            let identity = IdentityHandle(device.identity.clone());
            unsafe {
                *out = Box::into_raw(Box::new(DeviceHandle {
                    device: Arc::new(device),
                    identity,
                }))
            };
            0
        }
        Err(_) => -2,
    }
}
/// # Safety
/// Pass null or the unique owned device after all calls and identity borrows end.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_destroy(device: *mut DeviceHandle) {
    unsafe { destroy(device) };
}
/// # Safety
/// Borrow a live device. Its returned identity must not be freed or outlive the device.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_identity(
    device: *const DeviceHandle,
) -> *const IdentityHandle {
    unsafe { device.as_ref() }
        .map(|device| &device.identity as *const IdentityHandle)
        .unwrap_or(std::ptr::null())
}
/// # Safety
/// Borrow a live device. Provide a writable buffer of `capacity` bytes and a
/// separate writable length slot if non-null.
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
/// # Safety
/// Borrow a live device and a NUL-terminated peer. A non-null `expires` must
/// point to a separate writable timestamp.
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
/// # Safety
/// The same device, peer and timestamp requirements as [`ng_direct_device_permits_at`] apply.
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
/// # Safety
/// Borrow a live device and a readable NUL-terminated peer identifier.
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
            .map(|_| ())
    })();
    if result.is_ok() { 0 } else { -2 }
}
/// # Safety
/// Borrow a live device and peer. Zero days preserves the existing expiration.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_edit(
    device: *mut DeviceHandle,
    peer: *const c_char,
    caps: u32,
    days: u32,
) -> i32 {
    let result = (|| {
        let device = unsafe { device.as_ref() }.ok_or(Error::Invalid("invalid_device_handle"))?;
        device
            .device
            .edit_grant(&unsafe { string(peer) }?, caps, (days != 0).then_some(days))
    })();
    if result.is_ok() { 0 } else { -2 }
}

/// # Safety
/// Borrow a live device and a readable UTF-8 span, or pass null/0/0 to disable.
/// This call performs a slow hash and must run off the UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_password(
    device: *mut DeviceHandle,
    password: *const u8,
    length: usize,
    caps: u32,
) -> i32 {
    let Some(device) = (unsafe { device.as_ref() }) else {
        return -1;
    };
    let result = if password.is_null() && length == 0 && caps == 0 {
        device.device.disable_access_password()
    } else {
        let Ok(value) = (unsafe { bytes(password, length) }) else {
            return -1;
        };
        let Ok(value) = std::str::from_utf8(value) else {
            return -1;
        };
        device.device.set_access_password(value, caps)
    };
    match result {
        Ok(()) => 0,
        Err(Error::Invalid("remote_password_weak" | "invalid_direct_capabilities")) => -1,
        Err(_) => -2,
    }
}
/// # Safety
/// Borrow a live device and a readable NUL-terminated peer identifier.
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
/// # Safety
/// Keep the device and its storage callbacks live until this call returns.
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
/// # Safety
/// Keep the device and its storage callbacks live until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_direct_device_expire(device: *mut DeviceHandle) -> i32 {
    unsafe { ng_direct_device_expire_at(device, netgo_domain::now().timestamp()) }
}
/// # Safety
/// Borrow a live device and readable NUL-terminated address and mapping strings.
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
