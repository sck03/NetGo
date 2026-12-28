use super::*;

unsafe fn context<'a>(pointer: *mut c_void) -> &'a Context {
    unsafe { &*pointer.cast::<Context>() }
}
pub(super) unsafe extern "C" fn active(pointer: *mut c_void) -> i32 {
    let context = unsafe { context(pointer) };
    if context.stop.load(Ordering::Acquire) {
        return 0;
    }
    if let Ok(media) = context.media.try_lock() {
        if let Some(media) = media.as_ref() {
            return unsafe { (media.scope)(media.handle) };
        }
    }
    1
}
unsafe extern "C" fn status(pointer: *mut c_void, code: *const c_char) {
    let code = unsafe { CStr::from_ptr(code) }
        .to_str()
        .unwrap_or("remote_failed")
        .to_owned();
    unsafe { context(pointer) }
        .state
        .send_modify(|state| state.status = code);
}
unsafe extern "C" fn event(pointer: *mut c_void, json: *const c_char) {
    let Ok(value) = serde_json::from_slice::<Value>(unsafe { CStr::from_ptr(json) }.to_bytes())
    else {
        return;
    };
    if value["action"] == "input" && value["error"].is_null() && value["type"] != "text" {
        return;
    }
    let context = unsafe { context(pointer) };
    if let Ok(mut pending) = context.events.lock() {
        let progress = |item: &Value| {
            item["action"] == "video.stats"
                || (item["done"] == false && item["transfer_id"].is_number())
        };
        if (progress(&value) || value["transfer_id"].is_number())
            && let Some(index) = pending.iter().rposition(|old| {
                progress(old)
                    && old["action"] == value["action"]
                    && old["transfer_id"] == value["transfer_id"]
            })
        {
            pending.remove(index);
        }
        if pending.len() >= 128 {
            if let Some(index) = pending.iter().position(progress) {
                pending.remove(index);
            } else if progress(&value) {
                return;
            } else {
                pending.pop_front();
            }
        }
        pending.push_back(value);
    }
    context.state.send_modify(|_| {});
}
unsafe extern "C" fn frame(
    pointer: *mut c_void,
    width: u32,
    height: u32,
    stride: u32,
    data: *const u8,
    size: usize,
    format: u32,
) {
    let context = unsafe { context(pointer) };
    if context.stop.load(Ordering::Acquire)
        || !context.display_frames.load(Ordering::Acquire)
        || width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || stride < (width * 4)
        || size < (stride as usize) * (height as usize)
        || data.is_null()
    {
        return;
    }
    let source = unsafe { std::slice::from_raw_parts(data, size) };
    let row_bytes = width as usize * 4;
    let length = row_bytes * height as usize;
    // All native decoders and GPUI use packed BGRA. Only remove row padding.
    if format != 1 {
        return;
    }
    // Reuse a superseded frame when the UI could not consume it in time.
    let previous = context.state.borrow().frame.clone();
    let sequence = previous
        .as_ref()
        .map_or(1, |frame| frame.sequence.wrapping_add(1));
    let mut bytes = previous
        .and_then(|frame| frame.bytes.lock().ok()?.take())
        .unwrap_or_default();
    bytes.clear();
    bytes.reserve(length);
    if stride as usize == row_bytes {
        bytes.extend_from_slice(&source[..length]);
    } else {
        for row in source.chunks_exact(stride as usize).take(height as usize) {
            bytes.extend_from_slice(&row[..row_bytes]);
        }
    }
    let frame = Arc::new(Frame {
        width,
        height,
        sequence,
        bytes: Mutex::new(Some(bytes)),
    });
    context.state.send_modify(|state| state.frame = Some(frame));
}
unsafe extern "C" fn format(
    pointer: *mut c_void,
    width: u32,
    height: u32,
    fps: u32,
    caps: u32,
) -> i32 {
    let context = unsafe { context(pointer) };
    let result = context
        .with_media(|media| unsafe {
            (media.viewer_open)(media.handle, width, height, fps, caps, frame, pointer)
        })
        .unwrap_or(-1);
    context.state.send_modify(|state| state.capabilities = caps);
    result
}
unsafe extern "C" fn video(pointer: *mut c_void, bytes: *const u8, size: usize, time: i64) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe { (media.video)(media.handle, bytes, size, time) })
        .unwrap_or(-1)
}
unsafe extern "C" fn audio(pointer: *mut c_void, bytes: *const u8, size: usize) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe { (media.audio)(media.handle, bytes, size) })
        .unwrap_or(-1)
}
unsafe extern "C" fn input(
    pointer: *mut c_void,
    out: *mut c_char,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    unsafe {
        *length = 0;
    }
    let result = unsafe { context(pointer) }.input.take();
    match result {
        Ok(Some(value)) => {
            let bytes = value.to_string().into_bytes();
            if bytes.len() > capacity {
                return -1;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len());
                *length = bytes.len();
            }
            0
        }
        Ok(None) => 0,
        Err(_) => -1,
    }
}
unsafe extern "C" fn control_callback(
    pointer: *mut c_void,
    method: *const c_char,
    path: *const c_char,
    body: *const c_char,
    key: *const c_char,
    out: *mut c_char,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    unsafe {
        *length = 0;
    }
    let context = unsafe { context(pointer) };
    let site = context.site.clone().unwrap_or_default();
    let text = |pointer| {
        unsafe { CStr::from_ptr(pointer) }
            .to_str()
            .unwrap_or("")
            .to_owned()
    };
    let method = text(method);
    let request = if method == "CONTEXT" {
        json!({"operation":"remote_context","site":site})
    } else {
        json!({"operation":"remote_command","site":site,"method":method,"path":text(path),"body":text(body),"idempotency":text(key)})
    };
    let result = netgo_core::runtime().block_on(context.runtime.execute(request));
    let failed = result.is_err();
    let value = match result {
        Ok(value) => value,
        Err(error) => json!({"error":error.to_string()}),
    };
    let bytes = value.to_string().into_bytes();
    if bytes.len() > capacity {
        return -1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len());
        *length = bytes.len();
    }
    if failed { -1 } else { 0 }
}
unsafe extern "C" fn sign(
    pointer: *mut c_void,
    message: *const u8,
    size: usize,
    out: *mut u8,
) -> i32 {
    let context = unsafe { context(pointer) };
    let bytes = unsafe { std::slice::from_raw_parts(message, size) };
    let result=netgo_core::runtime().block_on(context.runtime.execute(json!({"operation":"sign_possession","site":context.site,"message":crypto::encode(bytes)}))).and_then(|value|crypto::fixed::<64>(value["signature"].as_str().unwrap_or("")));
    match result {
        Ok(bytes) => {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, 64);
            }
            0
        }
        Err(_) => -1,
    }
}
unsafe extern "C" fn open_host(
    pointer: *mut c_void,
    caps: u32,
    width: *mut u32,
    height: *mut u32,
    fps: *mut u32,
) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe { (media.host_open)(media.handle, caps, width, height, fps) })
        .unwrap_or(-1)
}
unsafe extern "C" fn poll_host(
    pointer: *mut c_void,
    kind: *mut u32,
    bytes: *mut u8,
    size: usize,
    length: *mut usize,
) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe { (media.host_poll)(media.handle, kind, bytes, size, length) })
        .unwrap_or(-1)
}
unsafe extern "C" fn host_input(
    pointer: *mut c_void,
    json: *const c_char,
    size: usize,
    active: Option<netgo_core::remote::callbacks::Active>,
    active_context: *mut c_void,
) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe {
            (media.input)(media.handle, json, size, active, active_context)
        })
        .unwrap_or(-1)
}
unsafe extern "C" fn host_clipboard(
    pointer: *mut c_void,
    get: i32,
    text: *const c_char,
    size: usize,
    out: *mut c_char,
    capacity: usize,
    length: *mut usize,
    active: Option<netgo_core::remote::callbacks::Active>,
    active_context: *mut c_void,
) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe {
            (media.clipboard)(
                media.handle,
                get,
                text,
                size,
                out,
                capacity,
                length,
                active,
                active_context,
            )
        })
        .unwrap_or(-1)
}
unsafe extern "C" fn host_close(pointer: *mut c_void) {
    if let Ok(mut media) = unsafe { context(pointer) }.media.lock() {
        if let Some(media) = media.as_mut() {
            unsafe { (media.close)(media.handle) };
        }
    }
}
unsafe extern "C" fn keyframe(pointer: *mut c_void) -> i32 {
    unsafe { context(pointer) }
        .with_media(|media| unsafe { (media.keyframe)(media.handle) })
        .unwrap_or(-1)
}
pub(super) unsafe extern "C" fn select_access(
    pointer: *mut c_void,
    peer: *const c_char,
    caps: u32,
    expires: *mut i64,
) -> u32 {
    let context = unsafe { context(pointer) };
    let code = unsafe { CStr::from_ptr(peer) }.to_str().unwrap_or("");
    if context.site.is_none()
        && let Ok(Some(until)) =
            context
                .runtime
                .device
                .permits(code, caps, netgo_domain::now().timestamp())
    {
        if !expires.is_null() {
            unsafe { *expires = until };
        }
        return caps;
    }
    let request_id = {
        let Ok(mut access) = context.access.lock() else {
            return 0;
        };
        access.id = access.id.wrapping_add(1);
        access.choice = None;
        access.id
    };
    context
        .state
        .send_modify(|state| state.consent = Some((request_id, code.into(), caps)));
    let start = netgo_core::clock::millis();
    loop {
        if context.stop.load(Ordering::Acquire)
            || netgo_core::clock::millis().saturating_sub(start) > 30000
        {
            context.state.send_modify(|state| state.consent = None);
            return 0;
        }
        if let Some((allowed, days)) = context
            .access
            .lock()
            .ok()
            .and_then(|mut access| access.choice.take())
        {
            context.state.send_modify(|state| state.consent = None);
            if allowed & CAP_VIEW == 0 || allowed & !caps != 0 {
                return 0;
            }
            if context.site.is_none() && days != 0 {
                if context
                    .runtime
                    .device
                    .remember(code, allowed, days)
                    .is_err()
                {
                    return 0;
                }
                if let Ok(Some(until)) =
                    context
                        .runtime
                        .device
                        .permits(code, allowed, netgo_domain::now().timestamp())
                {
                    if !expires.is_null() {
                        unsafe { *expires = until };
                    }
                }
            }
            return allowed;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
pub(super) fn client_options(context: &Arc<Context>, caps: u32) -> ClientOptions {
    ClientOptions {
        struct_size: std::mem::size_of::<ClientOptions>() as u32,
        abi_version: 4,
        site_id: std::ptr::null(),
        host_id: std::ptr::null(),
        capabilities: caps,
        context: Arc::as_ptr(context).cast_mut().cast(),
        active: Some(active),
        control: context.site.as_ref().map(|_| control_callback as _),
        sign: context.site.as_ref().map(|_| sign as _),
        input: Some(input),
        format: Some(format),
        video: Some(video),
        audio: Some(audio),
        status: Some(status),
        event: Some(event),
        tick: None,
    }
}
pub(super) fn host_options(context: &Arc<Context>, caps: u32, unattended: bool) -> HostOptions {
    HostOptions {
        struct_size: std::mem::size_of::<HostOptions>() as u32,
        abi_version: 5,
        site_id: std::ptr::null(),
        name: std::ptr::null(),
        platform: std::ptr::null(),
        exchange_directory: std::ptr::null(),
        capabilities: caps,
        unattended: u32::from(unattended),
        context: Arc::as_ptr(context).cast_mut().cast(),
        active: Some(active),
        control: context.site.as_ref().map(|_| control_callback as _),
        consent: None,
        open: Some(open_host),
        poll: Some(poll_host),
        input: Some(host_input),
        close: Some(host_close),
        clipboard: Some(host_clipboard),
        status: Some(status),
        request_keyframe: Some(keyframe),
    }
}
