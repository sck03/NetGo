//! C storage callbacks are borrowed under the native device lifetime contract.
use super::*;
use netgo_core::remote::device::DeviceStore;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceOptions {
    pub struct_size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub read:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut u8, usize, *mut usize) -> i32>,
    pub write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> i32>,
    pub startup: Option<unsafe extern "C" fn(*mut c_void, i32) -> i32>,
}
struct NativeDeviceStore(DeviceOptions);
// SAFETY: only adapter() constructs this wrapper after its unsafe caller accepts
// the C lifetime/threading contract. Safe Rust frontends provide their own store.
unsafe impl Send for NativeDeviceStore {}
unsafe impl Sync for NativeDeviceStore {}

impl DeviceOptions {
    /// # Safety
    /// The callbacks must be thread-safe and their context must outlive the device.
    pub(in crate::remote) unsafe fn adapter(self) -> Result<Arc<dyn DeviceStore>> {
        if self.read.is_none() || self.write.is_none() {
            return Err(Error::Invalid("direct_storage_required"));
        }
        Ok(Arc::new(NativeDeviceStore(self)))
    }
}

impl DeviceStore for NativeDeviceStore {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let callback = self.0.read.expect("validated");
        let mut buffer = vec![0; 16_384];
        let mut length = 0;
        if unsafe {
            callback(
                self.0.context,
                cstring(name).as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut length,
            )
        } != 0
            || length > buffer.len()
        {
            return Err(Error::Invalid("direct_storage_failed"));
        }
        buffer.truncate(length);
        Ok((length != 0).then_some(buffer))
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let callback = self.0.write.expect("validated");
        if unsafe {
            callback(
                self.0.context,
                cstring(name).as_ptr(),
                bytes.as_ptr(),
                bytes.len(),
            )
        } != 0
        {
            return Err(Error::Invalid("direct_storage_failed"));
        }
        Ok(())
    }
    fn startup(&self, enabled: bool) -> Result<()> {
        match self.0.startup {
            Some(callback) if unsafe { callback(self.0.context, i32::from(enabled)) } != 0 => {
                Err(Error::Invalid("direct_startup_failed"))
            }
            None if enabled => Err(Error::Invalid("direct_startup_unavailable")),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn oversized(
        _: *mut c_void,
        _: *const c_char,
        _: *mut u8,
        capacity: usize,
        length: *mut usize,
    ) -> i32 {
        unsafe { *length = capacity + 1 };
        0
    }
    unsafe extern "C" fn write(_: *mut c_void, _: *const c_char, _: *const u8, _: usize) -> i32 {
        0
    }

    fn options() -> DeviceOptions {
        DeviceOptions {
            struct_size: std::mem::size_of::<DeviceOptions>() as u32,
            abi_version: crate::remote::callbacks::DEVICE_ABI,
            context: std::ptr::null_mut(),
            read: Some(oversized),
            write: Some(write),
            startup: None,
        }
    }

    #[test]
    fn native_store_rejects_missing_callbacks_and_oversized_results() {
        let mut missing = options();
        missing.write = None;
        assert!(matches!(
            unsafe { missing.adapter() },
            Err(Error::Invalid("direct_storage_required"))
        ));
        let store = unsafe { options().adapter() }.unwrap();
        assert!(matches!(
            store.read("record"),
            Err(Error::Invalid("direct_storage_failed"))
        ));
        assert!(matches!(
            store.startup(true),
            Err(Error::Invalid("direct_startup_unavailable"))
        ));
        assert!(store.startup(false).is_ok());
    }
}
