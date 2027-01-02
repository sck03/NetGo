//! X11 uses XRandR + XTEST. Wayland always obtains a short-lived portal grant.
//! Both use the same bounded codec path and fail closed when the session locks.
use super::*;
use input::Input;
use netgo_domain::{CAP_AUDIO, CAP_INPUT, media::Capture};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use tokio::runtime::{Builder, Runtime};

mod pipeline;
mod portal;
mod x11;
pub use pipeline::supports_av1;
pub(super) use pipeline::{AudioPlayer, Viewer};
use pipeline::{Encoder, Recorder};

pub(super) fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
        || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
}
pub fn displays() -> Result<Vec<Display>> {
    if wayland() {
        return Ok(Vec::new());
    }
    x11::monitors()
}

enum Desktop {
    Wayland(Box<portal::Grant>),
    X11(Box<x11::Screen>),
}

struct Login {
    proxy: zbus::Proxy<'static>,
    checked: Cell<Option<Instant>>,
}
impl Login {
    async fn connect() -> Result<Self> {
        use zbus::proxy::{Builder, CacheProperties};
        let connection = zbus::Connection::system().await.map_err(unavailable)?;
        let proxy = Builder::<zbus::Proxy<'static>>::new(&connection)
            .destination("org.freedesktop.login1")
            .path("/org/freedesktop/login1/session/auto")
            .interface("org.freedesktop.login1.Session")
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(unavailable)?;
        Ok(Self {
            proxy,
            checked: Cell::new(None),
        })
    }
    fn active(&self, runtime: &Runtime) -> bool {
        if self
            .checked
            .get()
            .is_some_and(|last| last.elapsed() < Duration::from_millis(90))
        {
            return true;
        }
        let active = runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(300), async {
                let (active, locked) = tokio::join!(
                    self.proxy.get_property::<bool>("Active"),
                    self.proxy.get_property::<bool>("LockedHint")
                );
                matches!((active, locked), (Ok(true), Ok(false)))
            })
            .await
            .unwrap_or(false)
        });
        self.checked.set(active.then(Instant::now));
        active
    }
}
fn unavailable<T>(_: T) -> Error {
    capture_error()
}

fn active_login() -> Result<(Runtime, Login)> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let login = runtime.block_on(Login::connect())?;
    require_active(login.active(&runtime))?;
    Ok((runtime, login))
}

/// Check login1 on a blocking worker, without requesting a portal grant.
pub fn check_desktop() -> Result<()> {
    active_login().map(|_| ())
}

pub(super) struct Host {
    encoder: Option<Encoder>,
    audio: Option<Recorder>,
    desktop: Desktop,
    login: Login,
    runtime: Runtime,
    quality: u32,
    audio_turn: bool,
}
impl Host {
    pub fn prepare(mut caps: u32, id: u64, quality: u32, allowed: &Allowed) -> Result<(Self, u32)> {
        if !allowed() {
            return Err(Error::Cancelled);
        }
        gstreamer::init().map_err(unavailable)?;
        let (runtime, login) = active_login()?;
        let input = caps & CAP_INPUT != 0;
        let desktop = if wayland() {
            if id != 0 {
                return Err(Error::Invalid("remote_invalid_display"));
            }
            let grant = runtime.block_on(portal::Grant::request(input, allowed))?;
            if !grant.controls() {
                caps &= !CAP_INPUT;
            }
            Desktop::Wayland(Box::new(grant))
        } else {
            let screen = x11::Screen::new(id, input)?;
            if !screen.controls() {
                caps &= !CAP_INPUT;
            }
            Desktop::X11(Box::new(screen))
        };
        if caps & CAP_AUDIO != 0 && Recorder::new().is_err() {
            caps &= !CAP_AUDIO;
        }
        Ok((
            Self {
                encoder: None,
                audio: None,
                desktop,
                login,
                runtime,
                quality,
                audio_turn: false,
            },
            caps,
        ))
    }
    pub fn active(&self) -> bool {
        self.check_active().is_ok()
    }
    pub fn check_active(&self) -> Result<()> {
        require_active(self.login.active(&self.runtime))?;
        match &self.desktop {
            Desktop::Wayland(grant) if !grant.active() => Err(capture_error()),
            Desktop::Wayland(_) => Ok(()),
            Desktop::X11(screen) => screen.check_active(),
        }
    }
    pub fn display(&self) -> Display {
        match &self.desktop {
            Desktop::Wayland(grant) => grant.display(),
            Desktop::X11(screen) => screen.display(),
        }
    }
    pub fn can_switch_display(&self) -> bool {
        matches!(self.desktop, Desktop::X11(_))
    }
    pub fn configure(
        &mut self,
        quality: u32,
        display: Option<u64>,
        caps: u32,
        codec: Codec,
        allowed: &Allowed,
    ) -> Result<Format> {
        if !allowed() || !self.active() {
            return Err(Error::Forbidden);
        }
        match &mut self.desktop {
            Desktop::Wayland(grant) => {
                if display.is_some() {
                    return Err(Error::Forbidden);
                }
                let d = grant.display();
                let format = Format::capture(d.width, d.height, quality)?.with_codec(codec);
                let previous_fd = grant.take_source();
                let candidate = Encoder::new(|| self.runtime.block_on(grant.source()), format);
                match candidate {
                    Ok(encoder) if allowed() && grant.active() => {
                        self.encoder = Some(encoder);
                        drop(previous_fd);
                        self.quality = quality;
                        Ok(format)
                    }
                    candidate => {
                        drop(candidate);
                        grant.restore_source(previous_fd);
                        Err(capture_error())
                    }
                }
            }
            Desktop::X11(current) => {
                let screen = x11::Screen::new(
                    display.unwrap_or(current.display().id),
                    caps & CAP_INPUT != 0,
                )?;
                if caps & CAP_INPUT != 0 && !screen.controls() {
                    return Err(Error::Forbidden);
                }
                let d = screen.display();
                let format = Format::capture(d.width, d.height, quality)?.with_codec(codec);
                let encoder = Encoder::new(|| Ok(screen.source()), format)?;
                if !allowed() || !screen.active() {
                    return Err(Error::Forbidden);
                }
                self.encoder = Some(encoder);
                *current = Box::new(screen);
                self.quality = quality;
                Ok(format)
            }
        }
    }
    pub fn open(&mut self, caps: u32, codec: Codec) -> Result<Format> {
        let display = match &self.desktop {
            Desktop::Wayland(grant) => grant.display(),
            Desktop::X11(screen) => screen.display(),
        };
        let format =
            Format::capture(display.width, display.height, self.quality)?.with_codec(codec);
        let source = || match &mut self.desktop {
            Desktop::Wayland(grant) => self.runtime.block_on(grant.source()),
            Desktop::X11(screen) => Ok(screen.source()),
        };
        let encoder = Encoder::new(source, format)?;
        if caps & CAP_AUDIO != 0 {
            let audio = Recorder::new()?;
            audio.start()?;
            self.audio = Some(audio);
        }
        self.encoder = Some(encoder);
        Ok(format)
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        let encoder = self.encoder.as_mut().ok_or_else(capture_error)?;
        if !self.audio_turn
            && let Some(packet) = encoder.poll()?
        {
            self.audio_turn = true;
            return Ok(Some(packet));
        }
        if let Some(audio) = &mut self.audio {
            match audio.poll() {
                Ok(Some(packet)) => {
                    self.audio_turn = false;
                    return Ok(Some(packet));
                }
                Ok(None) => {}
                Err(_) => self.audio = None,
            }
        }
        if self.audio_turn {
            encoder.poll()
        } else {
            Ok(None)
        }
    }
    pub fn keyframe(&mut self) {
        if let Some(encoder) = &self.encoder {
            encoder.keyframe();
        }
    }
    pub fn close(&mut self) {
        self.encoder = None;
        self.audio = None;
        self.audio_turn = false;
        match &mut self.desktop {
            Desktop::Wayland(grant) => grant.disconnect(),
            Desktop::X11(screen) => screen.reset(),
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.close();
        if let Desktop::Wayland(grant) = &self.desktop {
            self.runtime.block_on(grant.close());
        }
    }
}
impl input::Injector for Host {
    fn send(&mut self, event: &Input) -> Result<()> {
        match &mut self.desktop {
            Desktop::Wayland(grant) => self.runtime.block_on(grant.send(event)),
            Desktop::X11(screen) => screen.send(event),
        }
    }
    fn prepare_text(&mut self, text: &str) -> Result<()> {
        match &mut self.desktop {
            Desktop::Wayland(_) => text.chars().try_for_each(|ch| character(ch).map(drop)),
            Desktop::X11(screen) => screen.prepare_text(text),
        }
    }
    fn character(&mut self, ch: char) -> Result<()> {
        match &mut self.desktop {
            Desktop::Wayland(grant) => self.runtime.block_on(grant.character(character(ch)?)),
            Desktop::X11(screen) => screen.character(ch),
        }
    }
}
fn character(ch: char) -> Result<u32> {
    let symbol = match ch {
        '\r' | '\n' => xkeysym::key::Return,
        '\t' => xkeysym::key::Tab,
        _ => xkeysym::Keysym::from_char(ch).raw(),
    };
    (symbol != 0).then_some(symbol).ok_or_else(unsupported)
}
fn keysym(code: u8, extended: bool) -> Result<u32> {
    use xkeysym::key::*;
    Ok(match u32::from(code) {
        0x41..=0x5a => a + u32::from(code) - 0x41,
        0x30..=0x39 => _0 + u32::from(code) - 0x30,
        0x70..=0x87 => F1 + u32::from(code) - 0x70,
        96..=105 => KP_0 + u32::from(code) - 96,
        8 => BackSpace,
        9 => Tab,
        13 if extended => KP_Enter,
        13 => Return,
        16 | 160 => Shift_L,
        161 => Shift_R,
        17 if extended => Control_R,
        17 | 162 => Control_L,
        163 => Control_R,
        18 if extended => Alt_R,
        18 | 164 => Alt_L,
        165 => Alt_R,
        19 => Pause,
        20 => Caps_Lock,
        27 => Escape,
        32 => space,
        33 => Page_Up,
        34 => Page_Down,
        35 => End,
        36 => Home,
        37 => Left,
        38 => Up,
        39 => Right,
        40 => Down,
        44 => Print,
        45 => Insert,
        46 => Delete,
        91 => Super_L,
        92 => Super_R,
        93 => Menu,
        106 => KP_Multiply,
        107 => KP_Add,
        108 => KP_Separator,
        109 => KP_Subtract,
        110 => KP_Decimal,
        111 => KP_Divide,
        144 => Num_Lock,
        145 => Scroll_Lock,
        186 => semicolon,
        187 => equal,
        188 => comma,
        189 => minus,
        190 => period,
        191 => slash,
        192 => grave,
        219 => bracketleft,
        220 => backslash,
        221 => bracketright,
        222 => apostrophe,
        _ => return Err(unsupported()),
    })
}
