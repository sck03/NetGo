//! Desktop media. Platform objects live and die on their owning threads.
//! No plugin loader, foreign frame pointers or platform handles in the UI.
use netgo_domain::{Error, Result, media::Codec};
use std::sync::Arc;

#[cfg(any(windows, target_os = "macos"))]
mod av1;
mod input;
#[cfg_attr(windows, path = "windows/mod.rs")]
#[cfg_attr(target_os = "macos", path = "apple/mod.rs")]
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
mod platform;
mod player;
mod share;
mod worker;
pub use platform::{check_desktop, displays, supports_av1};

/// On Wayland the system picker owns the scope for the entire session.
pub fn system_selects_display() -> bool {
    #[cfg(target_os = "linux")]
    return platform::wayland();
    #[cfg(not(target_os = "linux"))]
    false
}

fn require_active(active: bool) -> Result<()> {
    active
        .then_some(())
        .ok_or(Error::Unavailable("remote_desktop_locked"))
}
pub use player::{AudioOutput, Player};
pub use share::Share;

struct WorkerGuard(Arc<std::sync::atomic::AtomicBool>);
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}
pub type Allowed = Arc<dyn Fn() -> bool + Send + Sync>;
/// A sink may return an owned, superseded buffer to the same decoder.
type Sink = Arc<dyn Fn(Frame) -> Option<Vec<u8>> + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub id: u64,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

/// GPUI RenderImage uses tightly packed BGRA, including on little-endian macOS.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Format {
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    codec: Codec,
}

impl Format {
    fn capture(width: u32, height: u32, quality: u32) -> Result<Self> {
        let (fps, divisor, long, short) = match quality {
            1 => (15, 10, 960, 540),
            3 => (30, 6, 1920, 1080),
            4 => (60, 9, 1280, 720),
            _ => (30, 9, 1280, 720),
        };
        if width < 2 || height < 2 || width.max(height) > 32768 {
            return Err(Error::Invalid("remote_invalid_display"));
        }
        let scale = (long as f64 / width.max(height) as f64)
            .min(short as f64 / width.min(height) as f64)
            .min(1.);
        let even = |value: u32| ((value as f64 * scale) as u32 & !1).max(2);
        let (width, height) = (even(width), even(height));
        Ok(Self {
            width,
            height,
            fps,
            codec: Codec::H264,
            bitrate: (width * height * fps / divisor).clamp(800_000, 10_000_000),
        })
    }
    fn with_codec(mut self, codec: Codec) -> Self {
        self.codec = codec;
        if codec == Codec::Av1 {
            self.bitrate = self.bitrate * 3 / 4;
        }
        self
    }
    fn dimensions(self) -> (u32, u32, u32) {
        (self.width, self.height, self.fps)
    }
}

fn capture_error() -> Error {
    Error::Unavailable("remote_capture_unavailable")
}
fn decode_error() -> Error {
    Error::Unavailable("remote_decoder_failed")
}
fn unsupported() -> Error {
    Error::Unavailable("remote_input_unsupported")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_upscaling_or_landscape_assumption() {
        assert_eq!(
            Format::capture(2160, 3840, 3).unwrap().dimensions(),
            (1080, 1920, 30)
        );
        assert_eq!(
            Format::capture(3840, 2160, 4).unwrap().dimensions(),
            (1280, 720, 60)
        );
        assert_eq!(
            Format::capture(641, 481, 1).unwrap().dimensions(),
            (640, 480, 15)
        );
        assert!(Format::capture(0, 480, 1).is_err());
    }
}
