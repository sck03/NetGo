//! Platform bindings for the Rust client and remote session runtime.
#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "ios", test))]
mod apple_video;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;
mod platform_options;

// Generated assertions preserve C signatures, callbacks, field offsets and layout.
#[rustfmt::skip]
mod abi_contract;

mod remote;
pub use remote::ffi::*;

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
