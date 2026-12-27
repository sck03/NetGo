//! UI-independent session ownership. Native callbacks publish state through a watch channel.
use libloading::Library;
use netgo_core::{
    remote::{
        callbacks::{ClientOptions, HostOptions},
        device::{Device, DeviceOptions},
        engine::{Host, HostMode, Viewer, ViewerMode},
        input::InputQueue,
    },
    rpc::AgentClient,
    vault::{NativeVault, Vault},
};
use netgo_domain::{CAP_VIEW, Error, Result, crypto};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    ffi::{CStr, c_char, c_void},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub sequence: u64,
    pub bytes: Mutex<Option<Vec<u8>>>,
}
#[derive(Clone, Default)]
pub struct SessionState {
    pub status: String,
    pub capabilities: u32,
    pub frame: Option<Arc<Frame>>,
    pub events: VecDeque<Value>,
    pub consent: Option<(String, u32)>,
}
type FrameSink = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u8, usize, u32);
struct Media {
    _library: Library,
    prepare: unsafe extern "C" fn(
        *mut c_void,
        u32,
        Option<netgo_core::remote::callbacks::Active>,
        *mut c_void,
        *mut u32,
    ) -> i32,
    scope: unsafe extern "C" fn(*mut c_void) -> i32,
    quality: unsafe extern "C" fn(*mut c_void, u32) -> i32,
    handle: *mut c_void,
    viewer_open:
        unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, FrameSink, *mut c_void) -> i32,
    video: unsafe extern "C" fn(*mut c_void, *const u8, usize, i64) -> i32,
    audio: unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32,
    host_open: unsafe extern "C" fn(*mut c_void, u32, *mut u32, *mut u32, *mut u32) -> i32,
    host_poll: unsafe extern "C" fn(*mut c_void, *mut u32, *mut u8, usize, *mut usize) -> i32,
    input: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        usize,
        Option<netgo_core::remote::callbacks::Active>,
        *mut c_void,
    ) -> i32,
    clipboard: unsafe extern "C" fn(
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
    keyframe: unsafe extern "C" fn(*mut c_void) -> i32,
    close: unsafe extern "C" fn(*mut c_void),
    destroy: unsafe extern "C" fn(*mut c_void),
}
unsafe impl Send for Media {}
impl Media {
    fn new() -> Result<Self> {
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
        let library = unsafe { Library::new(directory.join(name)) }
            .map_err(|_| Error::Unavailable("platform_media_unavailable"))?;
        unsafe {
            let create = *library
                .get::<unsafe extern "C" fn() -> *mut c_void>(b"ng_media_create\0")
                .map_err(|_| Error::Unavailable("platform_media_incompatible"))?;
            let handle = create();
            if handle.is_null() {
                return Err(Error::Unavailable("platform_media_unavailable"));
            }
            Ok(Self {
                prepare: *library
                    .get(b"ng_media_prepare_host\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                scope: *library
                    .get(b"ng_media_session_active\0")
                    .map_err(|_| Error::Unavailable("platform_media_incompatible"))?,
                quality: *library
                    .get(b"ng_media_quality\0")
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
                _library: library,
                handle,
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
pub struct DeviceStore {
    pub vault: Arc<dyn Vault>,
    root: PathBuf,
}
unsafe extern "C" fn read_device(
    pointer: *mut c_void,
    name: *const c_char,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("");
    unsafe {
        *length = 0;
    }
    match store.vault.read(&format!("direct:{name}")) {
        Ok(Some(bytes)) if bytes.len() <= capacity => {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
                *length = bytes.len();
            }
            0
        }
        Ok(None) => 0,
        _ => -1,
    }
}
unsafe extern "C" fn write_device(
    pointer: *mut c_void,
    name: *const c_char,
    bytes: *const u8,
    length: usize,
) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("");
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
    if store.vault.write(&format!("direct:{name}"), bytes).is_ok() {
        0
    } else {
        -1
    }
}
unsafe extern "C" fn startup(pointer: *mut c_void, enabled: i32) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    if login_startup(&store.root, enabled != 0).is_ok() {
        0
    } else {
        -1
    }
}
pub struct Runtime {
    pub root: PathBuf,
    pub agent: AgentClient,
    pub device: Arc<Device>,
    _store: Arc<DeviceStore>,
}
impl Runtime {
    pub fn start_network(&self) -> Result<()> {
        let executable = std::env::current_exe()?
            .parent()
            .ok_or(Error::Invalid("invalid_application_path"))?
            .join(if cfg!(windows) {
                "netgo-agent.exe"
            } else {
                "netgo-agent"
            });
        if !executable.is_file() {
            return Err(Error::Unavailable("network_service_unavailable"));
        }
        #[cfg(windows)]
        {
            use windows::{
                Win32::{Foundation::HWND, UI::Shell::ShellExecuteW},
                core::PCWSTR,
            };
            let verb: Vec<_> = "runas\0".encode_utf16().collect();
            let file: Vec<_> = format!("{}\0", executable.display())
                .encode_utf16()
                .collect();
            let args: Vec<_> = format!(
                "--root \"{}\" --endpoint \"{}\" --token-file \"{}\"\0",
                self.root.join("network").display(),
                self.agent.endpoint,
                self.agent.token_file.display()
            )
            .encode_utf16()
            .collect();
            let instance = unsafe {
                ShellExecuteW(
                    Some(HWND::default()),
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(file.as_ptr()),
                    PCWSTR(args.as_ptr()),
                    PCWSTR::null(),
                    windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
                )
            };
            if instance.0 as usize <= 32 {
                return Err(Error::Unavailable("network_service_start_cancelled"));
            }
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let owner = unsafe { libc::getuid() };
            let root =
                PathBuf::from("/Library/Application Support/NetGo/client").join(owner.to_string());
            let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
            let command = format!(
                "{} --root {} --endpoint {} --token-file {} --owner-uid {} >/dev/null 2>&1 &",
                quote(&executable.to_string_lossy()),
                quote(&root.to_string_lossy()),
                quote(&self.agent.endpoint),
                quote(&self.agent.token_file.to_string_lossy()),
                owner
            );
            let script = format!(
                "do shell script \"{}\" with administrator privileges",
                command.replace('\\', "\\\\").replace('"', "\\\"")
            );
            std::process::Command::new("osascript")
                .args(["-e", &script])
                .spawn()?;
            return Ok(());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let owner = unsafe { libc::getuid() };
            std::process::Command::new("pkexec")
                .arg(executable)
                .args([
                    "--root",
                    &format!("/var/lib/netgo/client/{owner}"),
                    "--endpoint",
                    &self.agent.endpoint,
                    "--token-file",
                    &self.agent.token_file.to_string_lossy(),
                    "--owner-uid",
                    &owner.to_string(),
                ])
                .spawn()?;
            Ok(())
        }
    }
    pub fn new(root: PathBuf, smoke: bool) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&root)?;
        let vault: Arc<dyn Vault> = if smoke {
            Arc::new(MemoryVault::default())
        } else {
            Arc::new(NativeVault::new(root.join("vault")))
        };
        let store = Arc::new(DeviceStore {
            vault,
            root: root.clone(),
        });
        let device = Arc::new(Device::new(DeviceOptions {
            struct_size: std::mem::size_of::<DeviceOptions>() as u32,
            abi_version: 1,
            context: Arc::as_ptr(&store).cast_mut().cast(),
            read: Some(read_device),
            write: Some(write_device),
            startup: if smoke { None } else { Some(startup) },
        })?);
        Ok(Arc::new(Self {
            agent: AgentClient {
                endpoint: netgo_core::rpc::endpoint(&root),
                token_file: root.join("agent.token"),
            },
            root,
            device,
            _store: store,
        }))
    }
    pub async fn execute(&self, request: Value) -> Result<Value> {
        self.agent.execute(request).await
    }
    pub fn device_code(&self) -> String {
        self.device.identity.code.to_str().unwrap_or("").into()
    }
    pub fn context(self: &Arc<Self>, site: Option<String>) -> Arc<Context> {
        let (state, _) = watch::channel(SessionState::default());
        Arc::new(Context {
            runtime: self.clone(),
            site,
            stop: AtomicBool::new(false),
            state,
            input: InputQueue::default(),
            media: Mutex::new(None),
            decision: Mutex::new(None),
            quality: std::sync::atomic::AtomicU32::new(0),
        })
    }
    pub fn view(
        self: &Arc<Self>,
        invitation: &str,
        site: Option<(String, String)>,
        caps: u32,
    ) -> Result<RemoteJob> {
        let context = self.context(site.as_ref().map(|v| v.0.clone()));
        let options = client_options(&context, caps);
        let mode = if let Some((site, host)) = site {
            ViewerMode::Site { site, host }
        } else {
            let (endpoint, key) = netgo_core::remote::device::parse_invitation(invitation)?;
            if key == self.device.identity.key.verifying_key().to_bytes() {
                return Err(Error::Invalid("cannot_connect_this_device"));
            }
            ViewerMode::Direct {
                identity: self.device.identity.clone(),
                endpoint,
                key,
            }
        };
        let viewer = Viewer::new(options, mode)?;
        let worker = viewer.clone();
        let owned = context.clone();
        let thread = std::thread::spawn(move || {
            let _ = netgo_core::runtime().block_on(worker.run());
            owned.media.lock().ok().and_then(|mut media| media.take());
            owned.state.send_modify(|state| {
                state.status = "remote_disconnected".into();
                state.capabilities = 0;
            });
        });
        Ok(RemoteJob {
            context,
            owner: Owner::Viewer(viewer),
            thread: Some(thread),
        })
    }
    pub fn share(
        self: &Arc<Self>,
        address: &str,
        site: Option<String>,
        caps: u32,
        unattended: bool,
        quality: u32,
    ) -> Result<RemoteJob> {
        let context = self.context(site.clone());
        context.quality.store(quality, Ordering::Release);
        let options = host_options(&context, caps, unattended);
        let mode = if let Some(site) = site {
            HostMode::Site {
                site,
                name: hostname(),
                platform: if cfg!(windows) {
                    "windows"
                } else if cfg!(target_os = "macos") {
                    "macos"
                } else {
                    "linux"
                }
                .into(),
            }
        } else {
            HostMode::Direct {
                identity: self.device.identity.clone(),
                endpoint: std::net::SocketAddr::new(
                    address
                        .parse()
                        .map_err(|_| Error::Invalid("numeric_direct_address_required"))?,
                    29991,
                ),
                select: Some(select_access),
            }
        };
        let directory = self.root.join("exchange");
        std::fs::create_dir_all(&directory)?;
        let host = Arc::new(Mutex::new(None::<Arc<Host>>));
        let worker = host.clone();
        let owned = context.clone();
        let thread = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let mut actual = caps;
                let pointer = Arc::as_ptr(&owned).cast_mut().cast();
                let prepared = owned.with_media(|media| unsafe {
                    (media.quality)(media.handle, owned.quality.load(Ordering::Acquire));
                    (media.prepare)(media.handle, caps, Some(active), pointer, &mut actual)
                })?;
                if prepared != 0 || !netgo_domain::capabilities_valid(actual) || actual & !caps != 0
                {
                    return Err(Error::Unavailable("remote_capture_unavailable"));
                }
                let mut options = options;
                options.capabilities = actual;
                let host = Host::new(options, mode, directory.to_string_lossy().into_owned())?;
                if owned.stop.load(Ordering::Acquire) {
                    host.stop.cancel();
                    return Ok(());
                }
                *worker
                    .lock()
                    .map_err(|_| Error::Invalid("sharing_failed"))? = Some(host.clone());
                netgo_core::runtime().block_on(host.run())
            })();
            owned.media.lock().ok().and_then(|mut media| media.take());
            owned.state.send_modify(|state| {
                state.status = result
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "remote_closed".into());
                state.capabilities = 0;
            });
        });
        Ok(RemoteJob {
            context,
            owner: Owner::Host(host),
            thread: Some(thread),
        })
    }
}
fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "NetGo desktop".into())
}
fn login_startup(root: &std::path::Path, enabled: bool) -> Result<()> {
    let executable = std::env::current_exe()?;
    let label = format!(
        "NetGoDirect-{}",
        &crypto::hash(root.to_string_lossy().as_bytes())[..16]
    );
    #[cfg(windows)]
    {
        let value = format!(
            "\"{}\" --resume-direct --data-dir \"{}\"",
            executable.display(),
            root.display()
        );
        let arguments = if enabled {
            vec![
                "ADD".into(),
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
                "/v".into(),
                label,
                "/t".into(),
                "REG_SZ".into(),
                "/d".into(),
                value,
                "/f".into(),
            ]
        } else {
            vec![
                "DELETE".into(),
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
                "/v".into(),
                label,
                "/f".into(),
            ]
        };
        let output = std::process::Command::new("reg.exe")
            .args(arguments)
            .output()?;
        if enabled && !output.status.success() {
            return Err(Error::Invalid("direct_startup_failed"));
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let home =
            PathBuf::from(std::env::var_os("HOME").ok_or(Error::Invalid("home_unavailable"))?);
        let file = home
            .join("Library/LaunchAgents")
            .join(format!("org.netgo.{label}.plist"));
        let escape = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        if enabled {
            let xml = format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>org.netgo.{label}</string><key>ProgramArguments</key><array><string>{}</string><string>--resume-direct</string><string>--data-dir</string><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>",
                escape(&executable.to_string_lossy()),
                escape(&root.to_string_lossy())
            );
            netgo_core::vault::atomic_write(&file, xml.as_bytes())?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".config")
                .into_os_string()
        }));
        let file = home.join("autostart").join(format!("{label}.desktop"));
        if enabled {
            let quote = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=NetGo Desktop Sharing\nExec=\"{}\" --resume-direct --data-dir \"{}\"\nTerminal=false\n",
                quote(&executable.to_string_lossy()),
                quote(&root.to_string_lossy())
            );
            netgo_core::vault::atomic_write(&file, text.as_bytes())?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
        Ok(())
    }
}
#[derive(Default)]
struct MemoryVault(Mutex<std::collections::BTreeMap<String, Vec<u8>>>);
impl Vault for MemoryVault {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .lock()
            .map_err(|_| Error::Invalid("storage_failed"))?
            .get(scope)
            .cloned())
    }
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| Error::Invalid("storage_failed"))?
            .insert(scope.into(), bytes.to_vec());
        Ok(())
    }
}
pub struct Context {
    runtime: Arc<Runtime>,
    site: Option<String>,
    pub stop: AtomicBool,
    pub state: watch::Sender<SessionState>,
    pub input: InputQueue,
    media: Mutex<Option<Media>>,
    decision: Mutex<Option<(u32, u32)>>,
    quality: std::sync::atomic::AtomicU32,
}
impl Context {
    fn with_media<T>(&self, operation: impl FnOnce(&mut Media) -> T) -> Result<T> {
        let mut media = self
            .media
            .lock()
            .map_err(|_| Error::Unavailable("platform_media_unavailable"))?;
        if media.is_none() {
            *media = Some(Media::new()?);
        }
        Ok(operation(media.as_mut().expect("created")))
    }
    pub fn decide(&self, caps: u32, days: u32) {
        if let Ok(mut decision) = self.decision.lock() {
            *decision = Some((caps, days));
        }
    }
}
enum Owner {
    Viewer(Arc<Viewer>),
    Host(Arc<Mutex<Option<Arc<Host>>>>),
}
pub struct RemoteJob {
    pub context: Arc<Context>,
    owner: Owner,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl RemoteJob {
    pub fn shutdown(mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
    pub fn command(&self, request: Value) -> Result<()> {
        match &self.owner {
            Owner::Viewer(viewer) => viewer.command(request),
            _ => Err(Error::Invalid("viewer_required")),
        }
    }
    pub fn stop(&self) {
        self.context.stop.store(true, Ordering::Release);
        match &self.owner {
            Owner::Viewer(viewer) => viewer.stop.cancel(),
            Owner::Host(host) => {
                if let Ok(host) = host.lock() {
                    if let Some(host) = host.as_ref() {
                        host.stop.cancel();
                    }
                }
            }
        }
    }
}
impl Drop for RemoteJob {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            std::thread::spawn(move || {
                let _ = thread.join();
            });
        }
    }
}
unsafe fn context<'a>(pointer: *mut c_void) -> &'a Context {
    unsafe { &*pointer.cast::<Context>() }
}
unsafe extern "C" fn active(pointer: *mut c_void) -> i32 {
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
    if let Ok(value) =
        serde_json::from_str(unsafe { CStr::from_ptr(json) }.to_str().unwrap_or("{}"))
    {
        unsafe { context(pointer) }.state.send_modify(|state| {
            state.events.push_back(value);
            while state.events.len() > 128 {
                state.events.pop_front();
            }
        });
    }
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
    let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
    for row in source.chunks(stride as usize).take(height as usize) {
        bytes.extend_from_slice(&row[..width as usize * 4]);
    }
    if format == 1 {
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    let sequence = context
        .state
        .borrow()
        .frame
        .as_ref()
        .map(|frame| frame.sequence + 1)
        .unwrap_or(1);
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
unsafe extern "C" fn select_access(
    pointer: *mut c_void,
    peer: *const c_char,
    caps: u32,
    expires: *mut i64,
) -> u32 {
    let context = unsafe { context(pointer) };
    let code = unsafe { CStr::from_ptr(peer) }.to_str().unwrap_or("");
    if let Ok(Some(until)) =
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
    context
        .state
        .send_modify(|state| state.consent = Some((code.into(), caps)));
    let start = netgo_core::clock::millis();
    loop {
        if context.stop.load(Ordering::Acquire)
            || netgo_core::clock::millis().saturating_sub(start) > 30000
        {
            context.state.send_modify(|state| state.consent = None);
            return 0;
        }
        if let Some((allowed, days)) = context
            .decision
            .lock()
            .ok()
            .and_then(|mut decision| decision.take())
        {
            context.state.send_modify(|state| state.consent = None);
            if allowed & CAP_VIEW == 0 || allowed & !caps != 0 {
                return 0;
            }
            if days != 0 {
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
unsafe extern "C" fn consent(
    pointer: *mut c_void,
    peer: *const c_char,
    caps: u32,
    expires: *mut i64,
) -> i32 {
    i32::from(unsafe { select_access(pointer, peer, caps, expires) } & CAP_VIEW != 0)
}
fn client_options(context: &Arc<Context>, caps: u32) -> ClientOptions {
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
fn host_options(context: &Arc<Context>, caps: u32, unattended: bool) -> HostOptions {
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
        consent: Some(consent),
        open: Some(open_host),
        poll: Some(poll_host),
        input: Some(host_input),
        close: Some(host_close),
        clipboard: Some(host_clipboard),
        status: Some(status),
        request_keyframe: Some(keyframe),
    }
}
