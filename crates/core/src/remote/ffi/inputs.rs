//! Bounded input events and native receipts.
use super::*;
use crate::remote::input;
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_input_create() -> *mut InputQueue {
    Box::into_raw(Box::new(InputQueue::default()))
}
/// # Safety
/// Pass null or the unique owned queue after all producers and readers have stopped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_destroy(input: *mut InputQueue) {
    unsafe { destroy(input) };
}
/// # Safety
/// A non-null queue must remain live throughout this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_clear(input: *mut InputQueue) {
    if let Some(input) = unsafe { input.as_ref() } {
        input.clear();
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_input_text_limit() -> usize {
    input::TEXT_LIMIT
}
#[unsafe(no_mangle)]
pub extern "C" fn ng_remote_input_batch_limit() -> usize {
    input::BATCH_LIMIT
}
/// # Safety
/// Borrow a live queue and keep `json` readable for `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_remote_input_push(
    input: *mut InputQueue,
    json: *const c_char,
    length: usize,
) -> i32 {
    if length > input::BATCH_LIMIT {
        return -1;
    }
    let result = (|| -> Result<()> {
        let input = unsafe { input.as_ref() }.ok_or(Error::Invalid("invalid_input_handle"))?;
        input.push(serde_json::from_slice(unsafe {
            bytes(json.cast(), length)
        }?)?)
    })();
    if result.is_ok() { 0 } else { -1 }
}
/// # Safety
/// Borrow a live queue. Supply `capacity` writable bytes in `out` and a separate
/// writable `length` slot.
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
    if out.is_null() || capacity < input::BATCH_LIMIT {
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
