//! Opt-in Windows fixture. Only its pinned test peer receives a short lived grant.
#![cfg(windows)]
use netgo_core::remote::{
    device::{Identity, invitation},
    engine::{Host, HostMode},
    ports::{Allowed, Endpoint, Sharer},
};
use netgo_domain::{
    CAP_INPUT, CAP_VIEW, Error, Result, crypto,
    media::{Capture, Codec},
};
use netgo_media::Share;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
    core::w,
};

const CAPS: u32 = CAP_VIEW | CAP_INPUT;
const EXPECTED: u32 = (1 << 12) - 1;
static OBSERVED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn target_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let bit = match message {
        WM_LBUTTONDOWN => 1,
        WM_LBUTTONUP => 2,
        WM_KEYDOWN if w.0 == 135 => 4,
        WM_KEYUP if w.0 == 135 => 8,
        WM_RBUTTONDOWN => 16,
        WM_RBUTTONUP => 32,
        WM_MOUSEWHEEL if (w.0 >> 16) as i16 == 120 => 64,
        WM_CHAR if w.0 == '远' as usize => 128,
        WM_KEYDOWN if w.0 == 16 => 256,
        WM_KEYUP if w.0 == 16 => 512,
        WM_KEYDOWN if w.0 == 134 && OBSERVED.load(Ordering::Relaxed) & 512 != 0 => 1024,
        WM_KEYUP if w.0 == 134 && OBSERVED.load(Ordering::Relaxed) & 1024 != 0 => 2048,
        _ => 0,
    };
    if bit != 0 {
        OBSERVED.fetch_or(bit, Ordering::Relaxed);
        eprintln!(
            "native event: message={message:#x}, observed={:#x}",
            OBSERVED.load(Ordering::Relaxed)
        );
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

struct Target(HWND);
impl Target {
    fn open() -> windows::core::Result<Self> {
        OBSERVED.store(0, Ordering::Relaxed);
        unsafe {
            // Both APIs use the current thread's coordinate space, including DPI virtualization.
            let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let window = CreateWindowExW(
                WS_EX_TOPMOST,
                w!("STATIC"),
                w!("NetGo native input probe — mouse / F24 / Unicode / release"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                width / 4,
                height / 4,
                width / 2,
                height / 2,
                None,
                None,
                None,
                None,
            )?;
            SetWindowLongPtrW(window, GWLP_WNDPROC, target_proc as *const () as isize);
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
            let _ = SetFocus(Some(window));
            Ok(Self(window))
        }
    }
    fn pump(&self) {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Adapter {
    target: usize,
    share: Share,
    active: Arc<AtomicBool>,
    peer: String,
    status: Mutex<String>,
}
impl Endpoint for Adapter {
    fn capabilities(&self) -> u32 {
        self.share.capabilities()
    }
    fn active(&self) -> bool {
        self.active.load(Ordering::Acquire) && self.share.active()
    }
    fn check_active(&self) -> Result<()> {
        if !self.active.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        self.share.check_active()
    }
    fn status(&self, status: &str) {
        eprintln!("host status: {status}");
        *self.status.lock().unwrap() = status.into();
    }
    fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
        Err(Error::Forbidden)
    }
}
impl Sharer for Adapter {
    fn unattended(&self) -> bool {
        false
    }
    fn consent(&self, peer: &str, caps: u32, _: u32, _: Option<&mut i64>) -> u32 {
        if peer == self.peer && caps == CAPS {
            CAPS
        } else {
            0
        }
    }
    fn prefer_av1(&self) -> bool {
        false
    }
    fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)> {
        self.share.open(caps, codec)
    }
    fn poll(&self, _: &mut Vec<u8>) -> Result<Option<Capture>> {
        self.share.poll()
    }
    fn capture_signal(&self) -> Option<Arc<tokio::sync::Notify>> {
        Some(self.share.signal())
    }
    fn keyframe(&self) {
        self.share.keyframe();
    }
    fn close(&self) {
        self.share.close();
    }
    fn apply(
        &self,
        event: &netgo_domain::RemoteInput,
        allowed: Allowed,
    ) -> Result<netgo_domain::InputOutcome> {
        if unsafe { GetForegroundWindow() }.0 as usize != self.target {
            return Err(Error::Unavailable("remote_input_unavailable"));
        }
        self.share.apply(event, allowed)
    }
    fn release(&self) -> Result<()> {
        self.share.release()
    }
    fn clipboard(&self, _: Option<&str>, _: Allowed) -> Result<String> {
        Err(Error::Forbidden)
    }
}

struct Running {
    host: Arc<Host>,
    active: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<()>>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.host.stop.cancel();
        self.active.store(false, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
#[ignore = "requires an unlocked Windows desktop and the separately launched headless controller"]
fn remote_native_input_host() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let root = std::env::var_os("NETGO_INPUT_PROBE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| checkout.join(".cache/tests/remote-input-probe"));
    std::fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
    if !root.starts_with(&checkout) {
        return Err("probe output must stay inside this checkout".into());
    }
    let address = std::env::var("NETGO_INPUT_PROBE_ADDRESS")?;
    let peer = std::env::var("NETGO_INPUT_PROBE_PEER")?;
    crypto::fixed::<32>(&peer)?;
    let port = std::env::var("NETGO_INPUT_PROBE_PORT")
        .unwrap_or_else(|_| "29993".into())
        .parse()?;
    let timeout: u64 = std::env::var("NETGO_INPUT_PROBE_TIMEOUT_SECONDS")
        .unwrap_or_else(|_| "180".into())
        .parse()?;
    if !(10..=600).contains(&timeout) {
        return Err("probe timeout must be 10..=600 seconds".into());
    }
    let endpoint = std::net::SocketAddr::new(address.parse()?, port);
    let identity = Identity::new(crypto::random_bytes::<32>());
    let target = Target::open()?;
    target.pump();
    let active = Arc::new(AtomicBool::new(true));
    let live = active.clone();
    let share = Share::prepare(CAPS, 0, 1, Arc::new(move || live.load(Ordering::Acquire)))?;
    if share.capabilities() & CAPS != CAPS {
        return Err("native input is unavailable on this desktop".into());
    }
    let options = Arc::new(Adapter {
        target: target.0.0 as usize,
        share,
        active: active.clone(),
        peer: peer.clone(),
        status: Mutex::default(),
    });
    let exchange = root.join("exchange");
    std::fs::create_dir_all(&exchange)?;
    let host = Host::new(
        options.clone(),
        HostMode::Direct {
            identity: identity.clone(),
            endpoint,
        },
        exchange.to_string_lossy().into_owned(),
    )?;
    let worker = host.clone();
    let running = Running {
        host,
        active,
        thread: Some(std::thread::spawn(move || {
            netgo_core::runtime().block_on(worker.run())
        })),
    };
    let start = Instant::now();
    while *options.status.lock().unwrap() != "remote_host_ready" {
        target.pump();
        if running.thread.as_ref().unwrap().is_finished()
            || start.elapsed() > Duration::from_secs(15)
        {
            return Err(format!(
                "host did not become ready: {}",
                options.status.lock().unwrap()
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let ready = json!({ "invitation":invitation(&identity, &address, port, "")?, "peer":peer, "x":32768, "y":32768 });
    std::fs::write(
        root.join("host-ready.json"),
        serde_json::to_vec_pretty(&ready)?,
    )?;
    eprintln!("probe ready: {ready}");
    let mut passed_at = None;
    loop {
        target.pump();
        if OBSERVED.load(Ordering::Relaxed) == EXPECTED {
            let at = passed_at.get_or_insert_with(Instant::now);
            if at.elapsed() >= Duration::from_secs(2) {
                break;
            }
        }
        if start.elapsed() >= Duration::from_secs(timeout) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let observed = OBSERVED.load(Ordering::Relaxed);
    let report = json!({
        "success":observed == EXPECTED,
        "mouse_down":observed & 1 != 0, "mouse_up":observed & 2 != 0,
        "f24_down":observed & 4 != 0, "f24_up":observed & 8 != 0,
        "right_down":observed & 16 != 0, "right_up":observed & 32 != 0,
        "wheel":observed & 64 != 0, "unicode":observed & 128 != 0,
        "shift_down":observed & 256 != 0, "shift_released":observed & 512 != 0,
        "post_release_down":observed & 1024 != 0, "post_release_up":observed & 2048 != 0,
        "host_status":*options.status.lock().unwrap()
    });
    std::fs::write(
        root.join("native-result.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    eprintln!("native result: {report}");
    drop(running);
    if observed != EXPECTED {
        return Err("native window did not receive all expected mouse and keyboard events".into());
    }
    Ok(())
}
