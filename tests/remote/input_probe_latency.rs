//! Opt-in click → OS delivery → visible change in decoded H.264 on one machine.
//! Each sample waits for the matching color transition and all three receipts.
//! No input leaves the foreground test window, and no frame is stored.
use super::*;
use netgo_core::remote::{
    engine::{Viewer, ViewerMode},
    input::InputQueue,
    ports::Controller,
};
use netgo_domain::RemoteInput;
use netgo_media::Player;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, FillRect, GetDC, GetStockObject, HBRUSH, ReleaseDC, WHITE_BRUSH,
};

#[derive(Default)]
struct Screen {
    receipts: Vec<Instant>,
    changes: Vec<(bool, Instant)>,
    frames: Vec<Instant>,
    failure: Option<String>,
}

#[derive(Default)]
struct Monitor {
    input: InputQueue,
    player: Mutex<Option<Player>>,
    screen: Arc<Mutex<Screen>>,
}

impl Endpoint for Monitor {
    fn capabilities(&self) -> u32 {
        CAPS
    }
    fn active(&self) -> bool {
        true
    }
    fn status(&self, code: &str) {
        eprintln!("viewer status: {code}");
    }
    fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
        Err(Error::Forbidden)
    }
}

impl Controller for Monitor {
    fn event(&self, value: &Value) {
        if value["action"] == "input" {
            let mut state = self.screen.lock().unwrap();
            if value["error"].is_string() || value["ignored"] == true {
                state.failure = Some(value.to_string());
            }
            state.receipts.push(Instant::now());
        }
    }
    fn sign(&self, _: &[u8]) -> Result<[u8; 64]> {
        Err(Error::Forbidden)
    }
    fn input(&self) -> &InputQueue {
        &self.input
    }
    fn supports_av1(&self) -> bool {
        false
    }
    fn format(&self, w: u32, h: u32, fps: u32, caps: u32, codec: Codec) -> Result<()> {
        if caps & CAPS != CAPS || codec != Codec::H264 {
            return Err(Error::Forbidden);
        }
        let screen = self.screen.clone();
        *self.player.lock().unwrap() = Some(Player::new(w, h, fps, codec, move |frame| {
            // The primary display contains the centered half-screen test window.
            // Probe away from the moving cursor and title bar.
            let offset = ((h / 2) * w + w * 3 / 5) as usize * 4;
            let green = frame.bytes[offset + 1];
            let now = Instant::now();
            let mut state = screen.lock().unwrap();
            state.frames.push(now);
            if !(48..=208).contains(&green) {
                let white = green > 208;
                if state.changes.last().is_none_or(|entry| entry.0 != white) {
                    state.changes.push((white, now));
                }
            }
            Some(frame.bytes)
        })?);
        Ok(())
    }
    fn video(&self, data: &mut Vec<u8>, time: i64) -> Result<bool> {
        self.player
            .lock()
            .unwrap()
            .as_ref()
            .ok_or(Error::Cancelled)?
            .video(data, time)
    }
    fn take_keyframe_request(&self) -> bool {
        self.player
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(Player::take_keyframe_request)
    }
    fn audio(&self, _: Vec<u8>) {}
}

fn paint(target: &Target, white: bool) -> windows::core::Result<()> {
    // SAFETY: target owns the live test window on this thread. Stock brushes are borrowed.
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(target.0, &mut rect)?;
        let brush = HBRUSH(GetStockObject(if white { WHITE_BRUSH } else { BLACK_BRUSH }).0);
        let dc = GetDC(Some(target.0));
        let painted = FillRect(dc, &rect, brush);
        ReleaseDC(Some(target.0), dc);
        assert_ne!(painted, 0);
    }
    Ok(())
}

fn pump(target: &Target, deadline: Instant) {
    assert!(
        Instant::now() < deadline,
        "timed out waiting for test event"
    );
    // SAFETY: wake on messages for this thread and never consume another window's input.
    unsafe {
        let _ = MsgWaitForMultipleObjectsEx(None, 5, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
    target.pump();
    assert_eq!(
        unsafe { GetForegroundWindow() },
        target.0,
        "probe lost foreground"
    );
}

fn percentiles(mut values: Vec<Duration>) -> Value {
    values.sort_unstable();
    let ms = |p: usize| values[(values.len() * p).div_ceil(100) - 1].as_secs_f64() * 1_000.;
    json!({"samples":values.len(), "p50_ms":ms(50), "p95_ms":ms(95), "p99_ms":ms(99)})
}

#[test]
#[ignore = "requires an isolated interactive Windows desktop, foreground input and real codecs"]
fn click_to_decoded_change() -> std::result::Result<(), Box<dyn std::error::Error>> {
    if std::env::var("NETGO_LATENCY_PROBE").as_deref() != Ok("1") {
        return Err("set NETGO_LATENCY_PROBE=1 only on an isolated interactive desktop".into());
    }
    let target = Target::open()?;
    let (pixels, coords) = target.targets()?;
    target.pump();
    paint(&target, false)?;
    let host_key = Identity::new(crypto::random_bytes::<32>());
    let client = Identity::new(crypto::random_bytes::<32>());
    let live = Arc::new(AtomicBool::new(true));
    let active = live.clone();
    let adapter = Arc::new(Adapter {
        target: target.0.0 as usize,
        share: Share::prepare(CAPS, 0, 2, Arc::new(move || active.load(Ordering::Acquire)))?,
        active: live.clone(),
        peer: client.code.to_str()?.to_owned(),
        status: Mutex::default(),
        sequential: AtomicBool::new(false),
    });
    let endpoint = "127.0.0.1:29994".parse()?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/input-latency");
    std::fs::create_dir_all(root.join("exchange"))?;
    let host = Host::new(
        adapter.clone(),
        HostMode::Direct {
            identity: host_key.clone(),
            endpoint,
        },
        root.join("exchange").to_string_lossy().into_owned(),
    )?;
    let worker = host.clone();
    let _running = Running {
        host,
        active: live,
        thread: Some(std::thread::spawn(move || {
            netgo_core::runtime().block_on(worker.run())
        })),
    };
    let startup = Instant::now();
    while *adapter.status.lock().unwrap() != "remote_host_ready" {
        pump(&target, startup + Duration::from_secs(10));
    }
    let screen = Arc::new(Monitor::default());
    let mode = ViewerMode::direct(
        client,
        &invitation(&host_key, "127.0.0.1", endpoint.port(), "")?,
    )?;
    let viewer = Viewer::new(screen.clone(), mode)?;
    let started = Instant::now();
    let worker = viewer.clone();
    let task = netgo_core::runtime().spawn(async move { worker.run().await });
    let _cancel = viewer.stop.clone().drop_guard();
    while !matches!(
        screen.screen.lock().unwrap().changes.last(),
        Some((false, _))
    ) {
        pump(&target, started + Duration::from_secs(20));
    }
    let mut report = json!({"quality":"1280x720 at most, 30fps H.264", "first_decoded_ms":
        screen.screen.lock().unwrap().frames[0].duration_since(started).as_secs_f64()*1_000.});
    let mut samples = [Vec::new(), Vec::new()];
    // Alternate ABBA to balance dark/bright transitions and pointer positions.
    for n in 0..208 {
        let sequential = matches!(n % 4, 0 | 3);
        adapter.sequential.store(sequential, Ordering::Release);
        let white = n % 2 == 0;
        let idx = n % 2;
        let [x, y] = coords[idx];
        let events = vec![
            RemoteInput::Move { x, y },
            RemoteInput::Button {
                button: 1,
                down: true,
            },
            RemoteInput::Button {
                button: 1,
                down: false,
            },
        ];
        CLICKS.lock().unwrap().clear();
        OBSERVED.store(0, Ordering::Relaxed);
        let sent = Instant::now();
        screen.input.submit(events)?;
        let deadline = sent + Duration::from_secs(5);
        while OBSERVED.load(Ordering::Relaxed) & 3 != 3 {
            pump(&target, deadline);
        }
        let delivered = sent.elapsed();
        assert_eq!(*CLICKS.lock().unwrap(), [pixels[idx]]);
        paint(&target, white)?;
        loop {
            {
                let state = screen.screen.lock().unwrap();
                assert!(state.failure.is_none(), "{:?}", state.failure);
                if state.receipts.len() == (n + 1) * 3
                    && let Some(&(color, at)) = state.changes.last()
                    && color == white
                    && at > sent
                {
                    if n >= 8 {
                        samples[usize::from(sequential)].push([
                            delivered,
                            *state.receipts.last().unwrap() - sent,
                            at - sent,
                        ]);
                    }
                    break;
                }
            }
            pump(&target, deadline);
        }
    }
    viewer.stop.cancel();
    netgo_core::runtime().block_on(task)??;
    for (index, name) in ["grouped", "sequential"].iter().enumerate() {
        for (column, key) in ["target_mouse_up", "last_receipt", "decoded_color"]
            .iter()
            .enumerate()
        {
            report[*name][*key] =
                percentiles(samples[index].iter().map(|row| row[column]).collect());
        }
    }
    let state = screen.screen.lock().unwrap();
    report["decoded_interval"] = percentiles(
        state
            .frames
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .collect(),
    );
    std::fs::write(
        root.join("latency.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    eprintln!("{report}");
    Ok(())
}
