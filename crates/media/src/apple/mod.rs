//! ScreenCaptureKit delivers the chosen display, cursor and optional system audio.
//! VideoToolbox drives H.264. AV1 uses the same Rust-owned libaom path as Windows.
mod audio;
mod buffers;
mod capture;
mod desktop;
mod h264;

use super::*;
pub use desktop::displays;
use netgo_domain::{CAP_AUDIO, CAP_INPUT, media::Capture};
use objc2_core_graphics::*;

pub fn supports_av1() -> bool {
    true
}

pub fn check_desktop() -> Result<()> {
    require_active(desktop::active())
}

pub(super) fn input_allowed() -> bool {
    CGPreflightPostEventAccess()
}

pub(super) struct Host {
    display: Display,
    quality: u32,
    controls: desktop::Controls,
    screen: Option<capture::Screen>,
}

impl Host {
    pub fn prepare(mut caps: u32, id: u64, quality: u32, allowed: &Allowed) -> Result<(Self, u32)> {
        check_desktop()?;
        if !allowed() || !(CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess()) {
            return Err(capture_error());
        }
        let display = desktop::select(id)?;
        if caps & CAP_INPUT != 0
            && !(CGPreflightPostEventAccess() || (allowed() && CGRequestPostEventAccess()))
        {
            caps &= !CAP_INPUT;
        }
        if !objc2::available!(macos = 13.0) {
            caps &= !CAP_AUDIO;
        }
        Ok((
            Self {
                display,
                quality,
                controls: desktop::Controls::default(),
                screen: None,
            },
            caps,
        ))
    }
    pub fn active(&self) -> bool {
        self.check_active().is_ok()
    }
    pub fn check_active(&self) -> Result<()> {
        check_desktop()?;
        if !CGPreflightScreenCaptureAccess() {
            return Err(Error::Unavailable("remote_screen_denied"));
        }
        if desktop::select(self.display.id).ok() != Some(self.display) {
            Err(Error::Unavailable("remote_display_changed"))
        } else {
            Ok(())
        }
    }
    pub fn display(&self) -> Display {
        self.display
    }
    pub fn can_switch_display(&self) -> bool {
        true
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
        let display = desktop::select(display.unwrap_or(self.display.id))?;
        let format = Format::capture(display.width, display.height, quality)?.with_codec(codec);
        let screen = capture::Screen::new(display.id as u32, format, caps & CAP_AUDIO != 0)?;
        if !allowed() || !self.active() {
            return Err(Error::Forbidden);
        }
        self.screen = Some(screen);
        self.controls = desktop::Controls::new(display);
        self.display = display;
        self.quality = quality;
        Ok(format)
    }
    pub fn open(&mut self, caps: u32, codec: Codec) -> Result<Format> {
        let d = self.display;
        let format = Format::capture(d.width, d.height, self.quality)?.with_codec(codec);
        self.controls = desktop::Controls::new(d);
        self.screen = Some(capture::Screen::new(
            d.id as u32,
            format,
            caps & CAP_AUDIO != 0,
        )?);
        Ok(format)
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        self.screen.as_mut().ok_or_else(capture_error)?.poll()
    }
    pub fn keyframe(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.keyframe();
        }
    }
    pub fn close(&mut self) {
        self.screen = None;
    }
}

enum Decoder {
    H264(h264::Decoder),
    Av1(av1::Decoder),
}
pub(super) struct Viewer {
    decoder: Decoder,
}
impl Viewer {
    pub fn new(format: Format, sink: Sink) -> Result<Self> {
        let decoder = match format.codec {
            Codec::H264 => Decoder::H264(h264::Decoder::new(format, sink)),
            Codec::Av1 => Decoder::Av1(av1::Decoder::new(format, sink)?),
        };
        Ok(Self { decoder })
    }
    pub fn video(&mut self, data: Vec<u8>, time: i64) -> Result<()> {
        match &mut self.decoder {
            Decoder::H264(d) => d.submit(&data, time),
            Decoder::Av1(d) => d.submit(&data),
        }
    }
}

pub(super) struct AudioPlayer(audio::Player);
impl AudioPlayer {
    pub fn new() -> Result<Self> {
        audio::Player::new().map(Self)
    }
    pub fn play(&mut self, data: Vec<u8>) -> Result<()> {
        self.0.play(&data)
    }
}
