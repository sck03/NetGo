use super::*;
use std::collections::HashMap;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        randr::{self, ConnectionExt as _},
        xkb::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

fn connection() -> Result<(RustConnection, u32)> {
    let (conn, index) = x11rb::connect(None).map_err(unavailable)?;
    let root = conn
        .setup()
        .roots
        .get(index)
        .ok_or_else(capture_error)?
        .root;
    Ok((conn, root))
}
fn screens(conn: &RustConnection, root: u32) -> Result<Vec<Display>> {
    let geometry = conn
        .get_geometry(root)
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?;
    let (width, height) = (u32::from(geometry.width), u32::from(geometry.height));
    let mut choices = Vec::new();
    if let Some(mut reply) = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
    {
        reply.monitors.sort_by_key(|m| !m.primary);
        for m in reply.monitors {
            if m.name == 0
                || m.width < 2
                || m.height < 2
                || m.x < 0
                || m.y < 0
                || (m.x as u32 + u32::from(m.width)) > width
                || (m.y as u32 + u32::from(m.height)) > height
            {
                continue;
            }
            choices.push(Display {
                id: u64::from(m.name),
                left: i32::from(m.x),
                top: i32::from(m.y),
                width: u32::from(m.width),
                height: u32::from(m.height),
            });
        }
    }
    if choices.is_empty() {
        choices.push(Display {
            id: u64::from(root),
            left: 0,
            top: 0,
            width,
            height,
        });
    }
    Ok(choices)
}
pub(super) fn monitors() -> Result<Vec<Display>> {
    let (conn, root) = connection()?;
    screens(&conn, root)
}

type Layout = HashMap<u32, (u8, bool)>;
fn keyboard(conn: &RustConnection) -> Result<Layout> {
    let setup = conn.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode - first + 1;
    let map = conn
        .get_keyboard_mapping(first, count)
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?;
    if map.keysyms_per_keycode == 0 {
        return Err(unsupported());
    }
    let mut result = Layout::new();
    for (offset, levels) in map
        .keysyms
        .chunks_exact(map.keysyms_per_keycode as usize)
        .enumerate()
    {
        for (level, &symbol) in levels.iter().take(2).enumerate() {
            if symbol != 0 {
                let pair = (first + offset as u8, level == 1);
                if level == 0 {
                    result.insert(symbol, pair);
                } else {
                    result.entry(symbol).or_insert(pair);
                }
            }
        }
    }
    Ok(result)
}
pub(super) struct Screen {
    conn: RustConnection,
    root: u32,
    display: Display,
    layout: Layout,
    wheel: [i32; 2],
    failure: Cell<Option<&'static str>>,
}
impl Screen {
    pub fn new(id: u64, input: bool) -> Result<Self> {
        let (conn, root) = connection()?;
        let flags = randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE
            | randr::NotifyMask::CRTC_CHANGE;
        conn.randr_select_input(root, flags)
            .map_err(unavailable)?
            .check()
            .map_err(unavailable)?;
        let display = screens(&conn, root)?
            .into_iter()
            .find(|d| id == 0 || d.id == id)
            .ok_or(Error::Invalid("remote_invalid_display"))?;
        let layout = if input
            && conn
                .xtest_get_version(2, 2)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some()
            && conn
                .xkb_use_extension(1, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|reply| reply.supported)
        {
            keyboard(&conn).unwrap_or_default()
        } else {
            Layout::new()
        };
        Ok(Self {
            conn,
            root,
            display,
            layout,
            wheel: [0; 2],
            failure: Cell::new(None),
        })
    }
    pub fn active(&self) -> bool {
        self.check_active().is_ok()
    }
    pub fn check_active(&self) -> Result<()> {
        // XImageSrc captures a rectangle. A changed monitor layout invalidates
        // that selection, so never keep streaming the pixels now under it.
        while self.failure.get().is_none() {
            match self.conn.poll_for_event() {
                Ok(None) => break,
                Err(_) | Ok(Some(Event::Error(_))) => {
                    self.failure.set(Some("remote_capture_unavailable"));
                }
                Ok(Some(Event::RandrNotify(_) | Event::RandrScreenChangeNotify(_))) => {
                    self.failure.set(Some("remote_display_changed"));
                }
                _ => {}
            }
        }
        match self.failure.get() {
            None => Ok(()),
            Some(code) => Err(Error::Unavailable(code)),
        }
    }
    pub fn controls(&self) -> bool {
        !self.layout.is_empty()
    }
    pub fn display(&self) -> Display {
        self.display
    }
    pub fn source(&self) -> String {
        let d = self.display;
        format!(
            "ximagesrc use-damage=false show-pointer=true startx={} starty={} endx={} endy={}",
            d.left,
            d.top,
            d.left + d.width as i32 - 1,
            d.top + d.height as i32 - 1
        )
    }
    fn inject(&self, event: u8, code: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(event, code, 0, self.root, x, y, 0)
            .map_err(unavailable)?;
        Ok(())
    }
    fn button(&self, button: u8, down: bool) -> Result<()> {
        self.inject(
            if down {
                xproto::BUTTON_PRESS_EVENT
            } else {
                xproto::BUTTON_RELEASE_EVENT
            },
            button,
            0,
            0,
        )
    }
    fn key(&self, key: u8, down: bool) -> Result<()> {
        self.inject(
            if down {
                xproto::KEY_PRESS_EVENT
            } else {
                xproto::KEY_RELEASE_EVENT
            },
            key,
            0,
            0,
        )
    }
    fn lookup(&self, symbol: u32) -> Result<(u8, bool)> {
        self.layout.get(&symbol).copied().ok_or_else(unsupported)
    }
    pub fn reset(&mut self) {
        self.wheel = [0; 2];
    }
    pub fn send(&mut self, event: &Input) -> Result<()> {
        match *event {
            Input::Move { x, y } => {
                let d = self.display;
                let coordinate = |v: u16, base: i32, len: u32| {
                    i16::try_from(base + ((u32::from(v) * (len - 1) + 32767) / 65535) as i32)
                        .map_err(|_| unsupported())
                };
                self.inject(
                    xproto::MOTION_NOTIFY_EVENT,
                    0,
                    coordinate(x, d.left, d.width)?,
                    coordinate(y, d.top, d.height)?,
                )?;
            }
            Input::Button { button, down } => self.button(
                match button {
                    1 => 1,
                    2 => 3,
                    3 => 2,
                    _ => return Err(unsupported()),
                },
                down,
            )?,
            Input::Key {
                code,
                extended,
                down,
            } => self.key(self.lookup(keysym(code, extended)?)?.0, down)?,
            Input::Wheel { delta, horizontal } => {
                let accumulated = self.wheel[horizontal as usize] + delta.clamp(-1200, 1200);
                self.wheel[horizontal as usize] = accumulated % 120;
                let steps = accumulated / 120;
                let button = match (horizontal, steps > 0) {
                    (false, true) => 4,
                    (false, false) => 5,
                    (true, true) => 7,
                    (true, false) => 6,
                };
                for _ in 0..steps.unsigned_abs() {
                    self.button(button, true)?;
                    self.button(button, false)?;
                }
            }
            _ => return Err(unsupported()),
        }
        self.conn.flush().map_err(unavailable)
    }
    pub fn prepare_text(&mut self, text: &str) -> Result<()> {
        let state = self
            .conn
            .xkb_get_state(xkb::ID::USE_CORE_KBD.into())
            .map_err(unavailable)?
            .reply()
            .map_err(unavailable)?;
        // Only use levels we can prove match the text. Reject a group or
        // modifier we cannot express before emitting even the first character.
        if u8::from(state.group) != 0
            || u16::from(state.mods) & !u16::from(xproto::ModMask::M2) != 0
        {
            return Err(unsupported());
        }
        self.layout = keyboard(&self.conn)?;
        for ch in text.chars() {
            if self.lookup(character(ch)?)?.1 {
                self.lookup(xkeysym::key::Shift_L)?;
            }
        }
        Ok(())
    }
    pub fn character(&self, ch: char) -> Result<()> {
        let (key, shift) = self.lookup(character(ch)?)?;
        let modifier = if shift {
            Some(self.lookup(xkeysym::key::Shift_L)?.0)
        } else {
            None
        };
        if let Some(code) = modifier {
            self.key(code, true)?;
        }
        let result = self.key(key, true).and(self.key(key, false));
        if let Some(code) = modifier {
            self.key(code, false)?;
        }
        self.conn.flush().map_err(unavailable)?;
        result
    }
}

#[test]
#[ignore = "run in a disposable Xvfb display only"]
fn xvfb_moving_cursor() {
    assert_eq!(std::env::var("NETGO_TEST_XVFB").as_deref(), Ok("1"));
    for codec in [Codec::H264, Codec::Av1] {
        moving_cursor(codec);
    }
}
#[cfg(test)]
fn moving_cursor(codec: Codec) {
    gstreamer::init().unwrap();
    let mut screen = Screen::new(0, true).unwrap();
    assert!(screen.controls());
    screen.prepare_text("Ab 9!").unwrap();
    assert!(screen.prepare_text("abc😀").is_err());
    let d = screen.display();
    let format = Format::capture(d.width, d.height, 2)
        .unwrap()
        .with_codec(codec);
    let (width, height, fps) = format.dimensions();
    assert_eq!(fps, 30);
    assert!(
        width >= 320 && height >= 180,
        "use Xvfb at 320x180 or larger"
    );
    let (width, height) = (width as usize, height as usize);
    screen
        .conn
        .change_window_attributes(
            screen.root,
            &xproto::ChangeWindowAttributesAux::new().background_pixel(0x008040),
        )
        .unwrap()
        .check()
        .unwrap();
    screen
        .conn
        .clear_area(false, screen.root, 0, 0, 0, 0)
        .unwrap()
        .check()
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut viewer = Viewer::new(
        format,
        Arc::new(move |frame| {
            let _ = tx.send(frame);
            None
        }),
    )
    .unwrap();
    let mut encoder = Encoder::new(|| Ok(screen.source()), format).unwrap();
    let start = Instant::now();
    let mut frames = 0;
    let mut delivered = 0;
    let mut left = false;
    let mut right = false;
    while frames < 24 && start.elapsed() < Duration::from_secs(5) {
        let x = if frames % 8 < 4 { 16384 } else { 49152 };
        screen.send(&Input::Move { x, y: 32768 }).unwrap();
        assert!(screen.active());
        if let Some(Capture::Video(bytes)) = encoder.poll().unwrap() {
            viewer.video(bytes, delivered * 333333).unwrap();
            delivered += 1;
        }
        if let Ok(frame) = rx.try_recv() {
            assert_eq!(
                (frame.width as usize, frame.height as usize),
                (width, height)
            );
            // Green background must survive pointer moves. The single X cursor
            // cannot occupy both test positions even for one decoded frame.
            assert!(
                frame
                    .bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[1] > 90 && p[2] < 50 && p[3] == 255)
                    .count()
                    > width * height - 3200
            );
            let cursor = |x: usize| {
                (height / 2 - 16..height / 2 + 16).any(|y| {
                    (x - 15..x + 15).any(|xx| {
                        let offset = (y * width + xx) * 4;
                        let g = frame.bytes[offset + 1];
                        !(64..=196).contains(&g)
                    })
                })
            };
            let (a, b) = (cursor(width / 4), cursor(3 * width / 4));
            assert!(!(a && b), "stale cursor");
            left |= a;
            right |= b;
            frames += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(frames, 24);
    assert!(left && right, "missing cursor");
}
