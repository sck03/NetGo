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

pub(super) struct Host {
    display: Display,
    quality: u32,
    controls: desktop::Controls,
    screen: Option<capture::Screen>,
}

impl Host {
    pub fn prepare(mut caps: u32, id: u64, quality: u32, allowed: &Allowed) -> Result<(Self, u32)> {
        if !allowed()
            || !desktop::active()
            || !(CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess())
        {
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
        desktop::active() && desktop::select(self.display.id).ok() == Some(self.display)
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
    sound: Option<audio::Player>,
}
impl Viewer {
    pub fn new(format: Format, sink: Sink) -> Result<Self> {
        let decoder = match format.codec {
            Codec::H264 => Decoder::H264(h264::Decoder::new(format, sink)),
            Codec::Av1 => Decoder::Av1(av1::Decoder::new(format, sink)?),
        };
        Ok(Self {
            decoder,
            sound: None,
        })
    }
    pub fn video(&mut self, data: Vec<u8>, time: i64) -> Result<()> {
        match &mut self.decoder {
            Decoder::H264(d) => d.submit(&data, time),
            Decoder::Av1(d) => d.submit(&data),
        }
    }
    pub fn audio(&mut self, data: Vec<u8>) {
        if self.sound.is_none() {
            self.sound = audio::Player::new().ok();
        }
        if let Some(player) = &mut self.sound
            && player.play(&data).is_err()
        {
            self.sound = None;
        }
    }
}
