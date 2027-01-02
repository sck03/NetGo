//! Windows.Graphics.Capture owns compositing (including the cursor). D3D11
//! processes frames, Media Foundation provides H.264, WASAPI carries PCM.
mod audio;
mod capture;
mod codec;
mod desktop;
mod source;
mod surface;
use super::*;
use desktop::Desktop;
pub use desktop::displays;
use netgo_domain::{CAP_AUDIO, media::Capture};
use windows::{
    Win32::{Foundation::E_FAIL, Media::MediaFoundation::*, System::WinRT::*},
    core::{Interface, Result as WinResult},
};

pub fn supports_av1() -> bool {
    true
}
pub fn check_desktop() -> Result<()> {
    require_active(Desktop::unlocked())
}

struct Runtime;
impl Runtime {
    fn start() -> WinResult<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
            if let Err(err) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                RoUninitialize();
                return Err(err);
            }
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}

pub(super) struct Host {
    display: Display,
    input: desktop::InputState,
    quality: u32,
    capture: Option<capture::Screen>,
    audio: Option<audio::Recorder>,
    prefer_video: bool,
    _runtime: Runtime,
    _pixels: desktop::PhysicalPixels,
}
impl Host {
    pub fn prepare(mut caps: u32, id: u64, quality: u32, allowed: &Allowed) -> Result<(Self, u32)> {
        if !allowed() {
            return Err(Error::Cancelled);
        }
        check_desktop()?;
        let pixels = desktop::PhysicalPixels::enter()?;
        let runtime = Runtime::start().map_err(|_| capture_error())?;
        let display = Desktop::find(id)?;
        if caps & CAP_AUDIO != 0 && audio::Recorder::new().is_err() {
            caps &= !CAP_AUDIO;
        }
        Ok((
            Self {
                display,
                input: desktop::InputState::default(),
                quality,
                capture: None,
                audio: None,
                prefer_video: true,
                _runtime: runtime,
                _pixels: pixels,
            },
            caps,
        ))
    }

    pub fn active(&self) -> bool {
        Desktop::unlocked()
    }
    pub fn check_active(&self) -> Result<()> {
        require_active(self.active())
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
        _caps: u32,
        codec: Codec,
        allowed: &Allowed,
    ) -> Result<Format> {
        if !allowed() || !self.active() {
            return Err(Error::Forbidden);
        }
        let display = Desktop::find(display.unwrap_or(self.display.id))?;
        let screen = capture::Screen::new(display, quality, codec).map_err(|_| capture_error())?;
        let format = screen.format();
        if !allowed() || !self.active() {
            return Err(Error::Forbidden);
        }
        self.capture = Some(screen);
        self.display = display;
        self.quality = quality;
        self.prefer_video = true;
        Ok(format)
    }
    pub fn open(&mut self, caps: u32, codec: Codec) -> Result<Format> {
        self.display = Desktop::find(self.display.id)?;
        let screen =
            capture::Screen::new(self.display, self.quality, codec).map_err(|_| capture_error())?;
        let format = screen.format();
        if caps & CAP_AUDIO != 0 {
            self.audio = Some(
                audio::Recorder::new()
                    .map_err(|_| Error::Unavailable("remote_audio_unavailable"))?,
            );
        }
        self.capture = Some(screen);
        Ok(format)
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        let screen = self.capture.as_mut().ok_or_else(capture_error)?;
        if self.prefer_video
            && let Some(frame) = screen.poll().map_err(|_| capture_error())?
        {
            if matches!(frame, Capture::Format(..)) {
                self.display = Desktop::find(self.display.id)?;
            }
            self.prefer_video = false;
            return Ok(Some(frame));
        }
        if let Some(audio) = self.audio.as_mut() {
            match audio.poll() {
                Ok(Some(packet)) => {
                    self.prefer_video = true;
                    return Ok(Some(Capture::Audio(packet)));
                }
                Ok(None) => {}
                Err(_) => {
                    self.audio = None;
                }
            }
        }
        if !self.prefer_video {
            let frame = screen.poll().map_err(|_| capture_error())?;
            if matches!(frame, Some(Capture::Format(..))) {
                self.display = Desktop::find(self.display.id)?;
            }
            return Ok(frame);
        }
        Ok(None)
    }
    pub fn keyframe(&mut self) {
        if let Some(capture) = &mut self.capture {
            capture.keyframe();
        }
    }
    pub fn close(&mut self) {
        self.capture = None;
        self.audio = None;
    }
}

enum Decoder {
    H264(codec::Decoder),
    Av1(av1::Decoder),
}

pub(super) struct Viewer {
    decoder: Decoder,
    keyframe: bool,
    _runtime: Runtime,
}

impl Viewer {
    pub fn new(format: Format, sink: Sink) -> Result<Self> {
        let runtime = Runtime::start().map_err(|_| decode_error())?;
        let decoder = match format.codec {
            Codec::H264 => {
                Decoder::H264(codec::Decoder::new(format, sink).map_err(|_| decode_error())?)
            }
            Codec::Av1 => Decoder::Av1(av1::Decoder::new(format, sink)?),
        };
        Ok(Self {
            decoder,
            keyframe: false,
            _runtime: runtime,
        })
    }
    pub fn video(&mut self, data: Vec<u8>, time: i64) -> Result<()> {
        match &mut self.decoder {
            Decoder::H264(decoder) => {
                self.keyframe |= decoder.submit(&data, time).map_err(|_| decode_error())?;
                Ok(())
            }
            Decoder::Av1(decoder) => decoder.submit(&data),
        }
    }
    pub fn take_keyframe_request(&mut self) -> bool {
        std::mem::take(&mut self.keyframe)
    }
}

pub(super) struct AudioPlayer {
    sound: audio::Player,
    _runtime: Runtime,
}
impl AudioPlayer {
    pub fn new() -> Result<Self> {
        let runtime = Runtime::start().map_err(|_| decode_error())?;
        Ok(Self {
            sound: audio::Player::new().map_err(|_| decode_error())?,
            _runtime: runtime,
        })
    }
    pub fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        self.sound.play(&bytes).map_err(|_| decode_error())
    }
}

#[test]
#[ignore = "requires an unlocked, isolated interactive desktop"]
fn desktop_first_picture_and_restart() -> WinResult<()> {
    let _runtime = Runtime::start()?;
    assert!(Desktop::unlocked(), "no interactive desktop");
    for codec in [Codec::H264, Codec::Av1] {
        let mut screen = capture::Screen::new(Desktop::find(0).unwrap(), 1, codec)?;
        for _ in 0..2 {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            screen.keyframe();
            loop {
                if let Some(Capture::Video(data)) = screen.poll()?
                    && codec.random_access(&data)
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "timed out waiting for an independent picture"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
    Ok(())
}
