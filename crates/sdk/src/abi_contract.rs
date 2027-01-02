// Generated from public C headers by scripts/native_contracts.py; do not edit.
#![allow(dead_code, non_camel_case_types)]

// crates/sdk/include/netgo_remote.h

// crates/sdk/include/netgo_remote_client.h
const _: () = assert!(crate::remote::callbacks::CLIENT_ABI == 7);
type Expected_ng_remote_client_options_active = Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>;
type Expected_ng_remote_client_options_control = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *const std::ffi::c_char, *const std::ffi::c_char, *const std::ffi::c_char, *mut std::ffi::c_char, usize, *mut usize) -> i32>;
type Expected_ng_remote_client_options_sign = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, *mut u8) -> i32>;
type Expected_ng_remote_client_options_format = Option<unsafe extern "C" fn(*mut std::ffi::c_void, u32, u32, u32, u32, u32) -> i32>;
type Expected_ng_remote_client_options_video = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, i64) -> i32>;
type Expected_ng_remote_client_options_audio = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize) -> i32>;
type Expected_ng_remote_client_options_status = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> ()>;
type Expected_ng_remote_client_options_event = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> ()>;
type Expected_ng_remote_client_options_tick = Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> ()>;
#[repr(C)]
struct Expected_ng_remote_client_options {
    struct_size: u32,
    abi_version: u32,
    site_id: *const std::ffi::c_char,
    host_id: *const std::ffi::c_char,
    capabilities: u32,
    supports_av1: u32,
    context: *mut std::ffi::c_void,
    active: Expected_ng_remote_client_options_active,
    control: Expected_ng_remote_client_options_control,
    sign: Expected_ng_remote_client_options_sign,
    input_queue: *mut netgo_core::remote::input::InputQueue,
    format: Expected_ng_remote_client_options_format,
    video: Expected_ng_remote_client_options_video,
    audio: Expected_ng_remote_client_options_audio,
    status: Expected_ng_remote_client_options_status,
    event: Expected_ng_remote_client_options_event,
    tick: Expected_ng_remote_client_options_tick,
}
const _: () = {
    assert!(std::mem::size_of::<crate::remote::callbacks::ClientOptions>() == std::mem::size_of::<Expected_ng_remote_client_options>());
    assert!(std::mem::align_of::<crate::remote::callbacks::ClientOptions>() == std::mem::align_of::<Expected_ng_remote_client_options>());
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, struct_size) == std::mem::offset_of!(Expected_ng_remote_client_options, struct_size));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, abi_version) == std::mem::offset_of!(Expected_ng_remote_client_options, abi_version));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, site_id) == std::mem::offset_of!(Expected_ng_remote_client_options, site_id));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, host_id) == std::mem::offset_of!(Expected_ng_remote_client_options, host_id));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, capabilities) == std::mem::offset_of!(Expected_ng_remote_client_options, capabilities));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, supports_av1) == std::mem::offset_of!(Expected_ng_remote_client_options, supports_av1));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, context) == std::mem::offset_of!(Expected_ng_remote_client_options, context));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, active) == std::mem::offset_of!(Expected_ng_remote_client_options, active));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, control) == std::mem::offset_of!(Expected_ng_remote_client_options, control));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, sign) == std::mem::offset_of!(Expected_ng_remote_client_options, sign));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, input_queue) == std::mem::offset_of!(Expected_ng_remote_client_options, input_queue));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, format) == std::mem::offset_of!(Expected_ng_remote_client_options, format));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, video) == std::mem::offset_of!(Expected_ng_remote_client_options, video));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, audio) == std::mem::offset_of!(Expected_ng_remote_client_options, audio));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, status) == std::mem::offset_of!(Expected_ng_remote_client_options, status));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, event) == std::mem::offset_of!(Expected_ng_remote_client_options, event));
    assert!(std::mem::offset_of!(crate::remote::callbacks::ClientOptions, tick) == std::mem::offset_of!(Expected_ng_remote_client_options, tick));
};
fn fields_ng_remote_client_options(value: &crate::remote::callbacks::ClientOptions) {
    let _: &u32 = &value.struct_size;
    let _: &u32 = &value.abi_version;
    let _: &*const std::ffi::c_char = &value.site_id;
    let _: &*const std::ffi::c_char = &value.host_id;
    let _: &u32 = &value.capabilities;
    let _: &u32 = &value.supports_av1;
    let _: &*mut std::ffi::c_void = &value.context;
    let _: &Expected_ng_remote_client_options_active = &value.active;
    let _: &Expected_ng_remote_client_options_control = &value.control;
    let _: &Expected_ng_remote_client_options_sign = &value.sign;
    let _: &*mut netgo_core::remote::input::InputQueue = &value.input_queue;
    let _: &Expected_ng_remote_client_options_format = &value.format;
    let _: &Expected_ng_remote_client_options_video = &value.video;
    let _: &Expected_ng_remote_client_options_audio = &value.audio;
    let _: &Expected_ng_remote_client_options_status = &value.status;
    let _: &Expected_ng_remote_client_options_event = &value.event;
    let _: &Expected_ng_remote_client_options_tick = &value.tick;
}

const _: unsafe extern "C" fn(u32) -> i32 = crate::ng_remote_capabilities_valid;
const _: unsafe extern "C" fn(u32) -> i32 = crate::ng_remote_capabilities_view_only;
const _: unsafe extern "C" fn(*const std::ffi::c_char, usize) -> i32 = crate::ng_remote_file_name_valid;
const _: unsafe extern "C" fn() -> *mut netgo_core::remote::input::InputQueue = crate::ng_remote_input_create;
const _: unsafe extern "C" fn(*mut netgo_core::remote::input::InputQueue) -> () = crate::ng_remote_input_destroy;
const _: unsafe extern "C" fn(*mut netgo_core::remote::input::InputQueue) -> () = crate::ng_remote_input_clear;
const _: unsafe extern "C" fn() -> usize = crate::ng_remote_input_text_limit;
const _: unsafe extern "C" fn() -> usize = crate::ng_remote_input_batch_limit;
const _: unsafe extern "C" fn(*mut netgo_core::remote::input::InputQueue, *const std::ffi::c_char, usize) -> i32 = crate::ng_remote_input_push;
const _: unsafe extern "C" fn(*const crate::remote::callbacks::ClientOptions, *mut *mut crate::ViewerHandle) -> i32 = crate::ng_remote_client_create;
const _: unsafe extern "C" fn(*mut crate::ViewerHandle) -> i32 = crate::ng_remote_client_run;
const _: unsafe extern "C" fn(*mut crate::ViewerHandle, *const std::ffi::c_char, usize) -> i32 = crate::ng_remote_client_command;
const _: unsafe extern "C" fn(*mut crate::ViewerHandle) -> () = crate::ng_remote_client_cancel;
const _: unsafe extern "C" fn(*mut crate::ViewerHandle) -> () = crate::ng_remote_client_destroy;
const _: unsafe extern "C" fn(*const std::ffi::c_char, *const std::ffi::c_char, *const std::ffi::c_char) -> i32 = crate::ng_remote_control_cleanup_timeout;

// crates/sdk/include/netgo_remote_device.h
const _: () = assert!(crate::remote::callbacks::DEVICE_ABI == 2);
type Expected_ng_direct_device_options_read = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *mut u8, usize, *mut usize) -> i32>;
type Expected_ng_direct_device_options_write = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *const u8, usize) -> i32>;
type Expected_ng_direct_device_options_startup = Option<unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> i32>;
#[repr(C)]
struct Expected_ng_direct_device_options {
    struct_size: u32,
    abi_version: u32,
    context: *mut std::ffi::c_void,
    read: Expected_ng_direct_device_options_read,
    write: Expected_ng_direct_device_options_write,
    startup: Expected_ng_direct_device_options_startup,
}
const _: () = {
    assert!(std::mem::size_of::<crate::remote::callbacks::DeviceOptions>() == std::mem::size_of::<Expected_ng_direct_device_options>());
    assert!(std::mem::align_of::<crate::remote::callbacks::DeviceOptions>() == std::mem::align_of::<Expected_ng_direct_device_options>());
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, struct_size) == std::mem::offset_of!(Expected_ng_direct_device_options, struct_size));
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, abi_version) == std::mem::offset_of!(Expected_ng_direct_device_options, abi_version));
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, context) == std::mem::offset_of!(Expected_ng_direct_device_options, context));
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, read) == std::mem::offset_of!(Expected_ng_direct_device_options, read));
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, write) == std::mem::offset_of!(Expected_ng_direct_device_options, write));
    assert!(std::mem::offset_of!(crate::remote::callbacks::DeviceOptions, startup) == std::mem::offset_of!(Expected_ng_direct_device_options, startup));
};
fn fields_ng_direct_device_options(value: &crate::remote::callbacks::DeviceOptions) {
    let _: &u32 = &value.struct_size;
    let _: &u32 = &value.abi_version;
    let _: &*mut std::ffi::c_void = &value.context;
    let _: &Expected_ng_direct_device_options_read = &value.read;
    let _: &Expected_ng_direct_device_options_write = &value.write;
    let _: &Expected_ng_direct_device_options_startup = &value.startup;
}

const _: unsafe extern "C" fn(*const crate::remote::callbacks::DeviceOptions, *mut *mut crate::DeviceHandle) -> i32 = crate::ng_direct_device_create;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle) -> () = crate::ng_direct_device_destroy;
const _: unsafe extern "C" fn(*const crate::DeviceHandle) -> *const crate::IdentityHandle = crate::ng_direct_device_identity;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *mut std::ffi::c_char, usize, *mut usize) -> i32 = crate::ng_direct_device_snapshot;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char, u32, *mut i64) -> i32 = crate::ng_direct_device_permits;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char, u32, i64, *mut i64) -> i32 = crate::ng_direct_device_permits_at;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char, u32, u32) -> i32 = crate::ng_direct_device_remember;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char, u32, u32) -> i32 = crate::ng_direct_device_edit;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const u8, usize, u32) -> i32 = crate::ng_direct_device_password;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char) -> i32 = crate::ng_direct_device_revoke;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle) -> i32 = crate::ng_direct_device_expire;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, i64) -> i32 = crate::ng_direct_device_expire_at;
const _: unsafe extern "C" fn(*mut crate::DeviceHandle, *const std::ffi::c_char, *const std::ffi::c_char) -> i32 = crate::ng_direct_device_set_resume;

// crates/sdk/include/netgo_remote_direct.h
const _: unsafe extern "C" fn(*const u8, usize) -> *mut crate::IdentityHandle = crate::ng_direct_identity_create;
const _: unsafe extern "C" fn(*const crate::IdentityHandle) -> *const std::ffi::c_char = crate::ng_direct_public_code;
const _: unsafe extern "C" fn(*const crate::IdentityHandle, *const std::ffi::c_char, u16, *const std::ffi::c_char, *mut std::ffi::c_char, usize) -> i32 = crate::ng_direct_make_invitation;
const _: unsafe extern "C" fn(*const crate::IdentityHandle, *const std::ffi::c_char, *mut std::ffi::c_char, usize) -> i32 = crate::ng_direct_invitation_address;
const _: unsafe extern "C" fn(*mut crate::IdentityHandle) -> () = crate::ng_direct_identity_destroy;
const _: unsafe extern "C" fn(*const crate::remote::callbacks::HostOptions, *const crate::DeviceHandle, *const std::ffi::c_char, u16, *mut *mut crate::HostHandle) -> i32 = crate::ng_direct_host_create;
const _: unsafe extern "C" fn(*const crate::remote::callbacks::ClientOptions, *const crate::IdentityHandle, *const std::ffi::c_char, *const u8, usize, *mut *mut crate::ViewerHandle) -> i32 = crate::ng_direct_client_create;

// crates/sdk/include/netgo_remote_host.h
const _: () = assert!(crate::remote::callbacks::HOST_ABI == 8);
type Expected_ng_remote_host_options_active = Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>;
type Expected_ng_remote_host_options_control = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *const std::ffi::c_char, *const std::ffi::c_char, *const std::ffi::c_char, *mut std::ffi::c_char, usize, *mut usize) -> i32>;
type Expected_ng_remote_host_options_consent = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, u32, u32, *mut i64) -> u32>;
type Expected_ng_remote_host_options_open = Option<unsafe extern "C" fn(*mut std::ffi::c_void, u32, u32, *mut u32, *mut u32, *mut u32) -> i32>;
type Expected_ng_remote_host_options_poll = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32, *mut u8, usize, *mut usize) -> i32>;
type Expected_ng_remote_host_options_input = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, usize, Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>, *mut std::ffi::c_void) -> i32>;
type Expected_ng_remote_host_options_close = Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> ()>;
type Expected_ng_remote_host_options_clipboard = Option<unsafe extern "C" fn(*mut std::ffi::c_void, i32, *const std::ffi::c_char, usize, *mut std::ffi::c_char, usize, *mut usize, Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>, *mut std::ffi::c_void) -> i32>;
type Expected_ng_remote_host_options_status = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> ()>;
type Expected_ng_remote_host_options_request_keyframe = Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>;
#[repr(C)]
struct Expected_ng_remote_host_options {
    struct_size: u32,
    abi_version: u32,
    site_id: *const std::ffi::c_char,
    name: *const std::ffi::c_char,
    platform: *const std::ffi::c_char,
    exchange_directory: *const std::ffi::c_char,
    capabilities: u32,
    unattended: u32,
    prefer_av1: u32,
    context: *mut std::ffi::c_void,
    active: Expected_ng_remote_host_options_active,
    control: Expected_ng_remote_host_options_control,
    consent: Expected_ng_remote_host_options_consent,
    open: Expected_ng_remote_host_options_open,
    poll: Expected_ng_remote_host_options_poll,
    input: Expected_ng_remote_host_options_input,
    close: Expected_ng_remote_host_options_close,
    clipboard: Expected_ng_remote_host_options_clipboard,
    status: Expected_ng_remote_host_options_status,
    request_keyframe: Expected_ng_remote_host_options_request_keyframe,
}
const _: () = {
    assert!(std::mem::size_of::<crate::remote::callbacks::HostOptions>() == std::mem::size_of::<Expected_ng_remote_host_options>());
    assert!(std::mem::align_of::<crate::remote::callbacks::HostOptions>() == std::mem::align_of::<Expected_ng_remote_host_options>());
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, struct_size) == std::mem::offset_of!(Expected_ng_remote_host_options, struct_size));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, abi_version) == std::mem::offset_of!(Expected_ng_remote_host_options, abi_version));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, site_id) == std::mem::offset_of!(Expected_ng_remote_host_options, site_id));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, name) == std::mem::offset_of!(Expected_ng_remote_host_options, name));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, platform) == std::mem::offset_of!(Expected_ng_remote_host_options, platform));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, exchange_directory) == std::mem::offset_of!(Expected_ng_remote_host_options, exchange_directory));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, capabilities) == std::mem::offset_of!(Expected_ng_remote_host_options, capabilities));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, unattended) == std::mem::offset_of!(Expected_ng_remote_host_options, unattended));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, prefer_av1) == std::mem::offset_of!(Expected_ng_remote_host_options, prefer_av1));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, context) == std::mem::offset_of!(Expected_ng_remote_host_options, context));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, active) == std::mem::offset_of!(Expected_ng_remote_host_options, active));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, control) == std::mem::offset_of!(Expected_ng_remote_host_options, control));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, consent) == std::mem::offset_of!(Expected_ng_remote_host_options, consent));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, open) == std::mem::offset_of!(Expected_ng_remote_host_options, open));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, poll) == std::mem::offset_of!(Expected_ng_remote_host_options, poll));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, input) == std::mem::offset_of!(Expected_ng_remote_host_options, input));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, close) == std::mem::offset_of!(Expected_ng_remote_host_options, close));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, clipboard) == std::mem::offset_of!(Expected_ng_remote_host_options, clipboard));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, status) == std::mem::offset_of!(Expected_ng_remote_host_options, status));
    assert!(std::mem::offset_of!(crate::remote::callbacks::HostOptions, request_keyframe) == std::mem::offset_of!(Expected_ng_remote_host_options, request_keyframe));
};
fn fields_ng_remote_host_options(value: &crate::remote::callbacks::HostOptions) {
    let _: &u32 = &value.struct_size;
    let _: &u32 = &value.abi_version;
    let _: &*const std::ffi::c_char = &value.site_id;
    let _: &*const std::ffi::c_char = &value.name;
    let _: &*const std::ffi::c_char = &value.platform;
    let _: &*const std::ffi::c_char = &value.exchange_directory;
    let _: &u32 = &value.capabilities;
    let _: &u32 = &value.unattended;
    let _: &u32 = &value.prefer_av1;
    let _: &*mut std::ffi::c_void = &value.context;
    let _: &Expected_ng_remote_host_options_active = &value.active;
    let _: &Expected_ng_remote_host_options_control = &value.control;
    let _: &Expected_ng_remote_host_options_consent = &value.consent;
    let _: &Expected_ng_remote_host_options_open = &value.open;
    let _: &Expected_ng_remote_host_options_poll = &value.poll;
    let _: &Expected_ng_remote_host_options_input = &value.input;
    let _: &Expected_ng_remote_host_options_close = &value.close;
    let _: &Expected_ng_remote_host_options_clipboard = &value.clipboard;
    let _: &Expected_ng_remote_host_options_status = &value.status;
    let _: &Expected_ng_remote_host_options_request_keyframe = &value.request_keyframe;
}

const _: unsafe extern "C" fn(*const crate::remote::callbacks::HostOptions, *mut *mut crate::HostHandle) -> i32 = crate::ng_remote_host_create;
const _: unsafe extern "C" fn(*mut crate::HostHandle) -> i32 = crate::ng_remote_host_run;
const _: unsafe extern "C" fn(*mut crate::HostHandle) -> () = crate::ng_remote_host_cancel;
const _: unsafe extern "C" fn(*mut crate::HostHandle) -> () = crate::ng_remote_host_destroy;

// crates/sdk/include/netgo_sdk.h
const _: () = assert!(crate::platform_options::PLATFORM_ABI == 2);
type Expected_ng_platform_options_read = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *mut u8, usize, *mut usize) -> i32>;
type Expected_ng_platform_options_write = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, *const u8, usize) -> i32>;
type Expected_ng_platform_options_configure = Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, u64) -> i32>;
type Expected_ng_platform_options_write_packet = Option<unsafe extern "C" fn(*mut std::ffi::c_void, u64, *const u8, usize) -> i32>;
#[repr(C)]
struct Expected_ng_platform_options {
    struct_size: u32,
    abi_version: u32,
    context: *mut std::ffi::c_void,
    read: Expected_ng_platform_options_read,
    write: Expected_ng_platform_options_write,
    configure: Expected_ng_platform_options_configure,
    write_packet: Expected_ng_platform_options_write_packet,
}
const _: () = {
    assert!(std::mem::size_of::<crate::platform_options::PlatformOptions>() == std::mem::size_of::<Expected_ng_platform_options>());
    assert!(std::mem::align_of::<crate::platform_options::PlatformOptions>() == std::mem::align_of::<Expected_ng_platform_options>());
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, struct_size) == std::mem::offset_of!(Expected_ng_platform_options, struct_size));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, abi_version) == std::mem::offset_of!(Expected_ng_platform_options, abi_version));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, context) == std::mem::offset_of!(Expected_ng_platform_options, context));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, read) == std::mem::offset_of!(Expected_ng_platform_options, read));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, write) == std::mem::offset_of!(Expected_ng_platform_options, write));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, configure) == std::mem::offset_of!(Expected_ng_platform_options, configure));
    assert!(std::mem::offset_of!(crate::platform_options::PlatformOptions, write_packet) == std::mem::offset_of!(Expected_ng_platform_options, write_packet));
};
fn fields_ng_platform_options(value: &crate::platform_options::PlatformOptions) {
    let _: &u32 = &value.struct_size;
    let _: &u32 = &value.abi_version;
    let _: &*mut std::ffi::c_void = &value.context;
    let _: &Expected_ng_platform_options_read = &value.read;
    let _: &Expected_ng_platform_options_write = &value.write;
    let _: &Expected_ng_platform_options_configure = &value.configure;
    let _: &Expected_ng_platform_options_write_packet = &value.write_packet;
}

const _: unsafe extern "C" fn(*const u8, usize) -> i32 = crate::ng_profile_validate;
#[cfg(target_os = "ios")]
const _: unsafe extern "C" fn(*const std::ffi::c_char, *const crate::platform_options::PlatformOptions, *mut *mut crate::ios::ClientHandle) -> i32 = crate::ios::ng_client_create;
#[cfg(target_os = "ios")]
const _: unsafe extern "C" fn(*mut crate::ios::ClientHandle, *const u8, usize, Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>, *mut std::ffi::c_void, Option<unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize) -> ()>) -> i32 = crate::ios::ng_client_request;
#[cfg(target_os = "ios")]
const _: unsafe extern "C" fn(*mut crate::ios::ClientHandle, u64, *const u8, usize) -> i32 = crate::ios::ng_client_deliver_packet;
#[cfg(target_os = "ios")]
const _: unsafe extern "C" fn(*mut crate::ios::ClientHandle) -> () = crate::ios::ng_client_cancel;
#[cfg(target_os = "ios")]
const _: unsafe extern "C" fn(*mut crate::ios::ClientHandle) -> i32 = crate::ios::ng_client_destroy;

// apps/apple/Bridge/NetGoApple.h
#[cfg(any(target_os = "ios", test))]
#[repr(C)]
struct Expected_ng_apple_span {
    data: *const u8,
    size: usize,
}
#[cfg(any(target_os = "ios", test))]
const _: () = {
    assert!(std::mem::size_of::<crate::apple_video::Span>() == std::mem::size_of::<Expected_ng_apple_span>());
    assert!(std::mem::align_of::<crate::apple_video::Span>() == std::mem::align_of::<Expected_ng_apple_span>());
    assert!(std::mem::offset_of!(crate::apple_video::Span, data) == std::mem::offset_of!(Expected_ng_apple_span, data));
    assert!(std::mem::offset_of!(crate::apple_video::Span, size) == std::mem::offset_of!(Expected_ng_apple_span, size));
};
#[cfg(any(target_os = "ios", test))]
fn fields_ng_apple_span(value: &crate::apple_video::Span) {
    let _: &*const u8 = &value.data;
    let _: &usize = &value.size;
}

#[cfg(any(target_os = "ios", test))]
#[repr(C)]
struct Expected_ng_apple_sample {
    picture: crate::apple_video::Span,
    config: crate::apple_video::Span,
    pps: crate::apple_video::Span,
}
#[cfg(any(target_os = "ios", test))]
const _: () = {
    assert!(std::mem::size_of::<crate::apple_video::Sample>() == std::mem::size_of::<Expected_ng_apple_sample>());
    assert!(std::mem::align_of::<crate::apple_video::Sample>() == std::mem::align_of::<Expected_ng_apple_sample>());
    assert!(std::mem::offset_of!(crate::apple_video::Sample, picture) == std::mem::offset_of!(Expected_ng_apple_sample, picture));
    assert!(std::mem::offset_of!(crate::apple_video::Sample, config) == std::mem::offset_of!(Expected_ng_apple_sample, config));
    assert!(std::mem::offset_of!(crate::apple_video::Sample, pps) == std::mem::offset_of!(Expected_ng_apple_sample, pps));
};
#[cfg(any(target_os = "ios", test))]
fn fields_ng_apple_sample(value: &crate::apple_video::Sample) {
    let _: &crate::apple_video::Span = &value.picture;
    let _: &crate::apple_video::Span = &value.config;
    let _: &crate::apple_video::Span = &value.pps;
}

#[cfg(any(target_os = "ios", test))]
const _: unsafe extern "C" fn(u32, u32, u32) -> *mut crate::apple_video::Video = crate::apple_video::ng_apple_video_create;
#[cfg(any(target_os = "ios", test))]
const _: unsafe extern "C" fn(*mut crate::apple_video::Video, *const u8, usize, *mut crate::apple_video::Sample) -> i32 = crate::apple_video::ng_apple_video_convert;
#[cfg(any(target_os = "ios", test))]
const _: unsafe extern "C" fn(*mut crate::apple_video::Video) -> () = crate::apple_video::ng_apple_video_destroy;
