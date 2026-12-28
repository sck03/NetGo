use super::*;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Display {
    pub id: u64,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

type FrameSink = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u8, usize, u32);
pub(super) struct Media {
    pub(super) _library: Library,
    pub(super) prepare: unsafe extern "C" fn(
        *mut c_void,
        u32,
        Option<netgo_core::remote::callbacks::Active>,
        *mut c_void,
        *mut u32,
    ) -> i32,
    pub(super) scope: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) configure: unsafe extern "C" fn(*mut c_void, u32, u64) -> i32,
    pub(super) handle: *mut c_void,
    pub(super) viewer_open:
        unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, FrameSink, *mut c_void) -> i32,
    pub(super) video: unsafe extern "C" fn(*mut c_void, *const u8, usize, i64) -> i32,
    pub(super) audio: unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32,
    pub(super) host_open:
        unsafe extern "C" fn(*mut c_void, u32, *mut u32, *mut u32, *mut u32) -> i32,
    pub(super) host_poll:
        unsafe extern "C" fn(*mut c_void, *mut u32, *mut u8, usize, *mut usize) -> i32,
    pub(super) input: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        usize,
        Option<netgo_core::remote::callbacks::Active>,
        *mut c_void,
    ) -> i32,
    pub(super) clipboard: unsafe extern "C" fn(
        *mut c_void,
        i32,
        *const c_char,
        usize,
        *mut c_char,
        usize,
        *mut usize,
        Option<netgo_core::remote::callbacks::Active>,
        *mut c_void,
    ) -> i32,
    pub(super) keyframe: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) close: unsafe extern "C" fn(*mut c_void),
    pub(super) destroy: unsafe extern "C" fn(*mut c_void),
}
unsafe impl Send for Media {}
impl Media {
    fn library() -> Result<Library> {
        let directory = std::env::current_exe()?
            .parent()
            .ok_or(Error::Invalid("invalid_application_path"))?
            .to_path_buf();
        let name = if cfg!(windows) {
            "netgo_media.dll"
        } else if cfg!(target_os = "macos") {
            "libnetgo_media.dylib"
        } else {
            "libnetgo_media.so"
        };
        // SAFETY: only the application-owned media library is loaded, with a fixed ABI.
        unsafe { Library::new(directory.join(name)) }
            .map_err(|_| Error::Unavailable("platform_media_unavailable"))
    }
    pub(super) fn displays() -> Result<Vec<Display>> {
        let library = Self::library()?;
        let mut items = [Display::default(); 32];
        let count = unsafe {
            let enumerate = library
                .get::<unsafe extern "C" fn(*mut Display, usize) -> i32>(b"ng_media_displays\0")
                .map_err(|_| Error::Unavailable("platform_media_incompatible"))?;
            enumerate(items.as_mut_ptr(), items.len())
        };
        items
            .get(..count as usize)
            .map(<[Display]>::to_vec)
            .ok_or(Error::Unavailable("remote_invalid_display"))
    }
    pub(super) fn new() -> Result<Self> {
        let library = Self::library()?;
        unsafe {
            let create = *library
                .get::<unsafe extern "C" fn() -> *mut c_void>(b"ng_media_create\0")
                .map_err(|_| Error::Unavailable("platform_media_incompatible"))?;
            // Resolve the complete ABI before allocating anything in the native library.
            Ok(Self {
                prepare: *library
                    .get(b"ng_media_prepare_host\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                scope: *library
                    .get(b"ng_media_session_active\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                configure: *library
                    .get(b"ng_media_configure_host\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                viewer_open: *library
                    .get(b"ng_media_viewer_open\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                video: *library
                    .get(b"ng_media_video\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                audio: *library
                    .get(b"ng_media_audio\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                host_open: *library
                    .get(b"ng_media_host_open\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                host_poll: *library
                    .get(b"ng_media_host_poll\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                input: *library
                    .get(b"ng_media_input\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                clipboard: *library
                    .get(b"ng_media_clipboard\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                keyframe: *library
                    .get(b"ng_media_keyframe\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                close: *library
                    .get(b"ng_media_close\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                destroy: *library
                    .get(b"ng_media_destroy\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                handle: {
                    let handle = create();
                    if handle.is_null() {
                        return Err(Error::Unavailable("platform_media_unavailable"));
                    }
                    handle
                },
                _library: library,
            })
        }
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.handle);
            (self.destroy)(self.handle);
        }
    }
}
