//! Portable C record; its TUN implementation is compiled only for iOS.
use std::ffi::{c_char, c_void};
pub const PLATFORM_ABI: u32 = 2;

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
