//! Safe, synchronous session boundaries. The engine owns timing and authorization.
//! Implementations can use Rust directly or adapt a caller-owned native ABI.
use netgo_domain::{
    Error, InputOutcome, RemoteInput, Result,
    media::{Capture, Codec, PictureConfig, PictureSettings},
};
use serde_json::Value;
use std::sync::Arc;

/// Recheck immediately before performing each deferred local action.
pub type Allowed = Arc<dyn Fn() -> bool + Send + Sync>;
/// A cancelled viewer may still need to release its server reservation.
pub fn cleanup_timeout_ms(method: &str, path: &str) -> i32 {
    if method == "DELETE" && path.starts_with("/netgo/v5/remote/sessions/") {
        3000
    } else {
        0
    }
}

pub trait Endpoint: Send + Sync {
    fn capabilities(&self) -> u32;
    fn active(&self) -> bool;
    /// Preserve a terminal local failure instead of reporting every stop as cancellation.
    fn check_active(&self) -> Result<()> {
        if self.active() {
            Ok(())
        } else {
            Err(Error::Cancelled)
        }
    }
    fn status(&self, code: &str);
    fn control(&self, method: &str, path: &str, body: Option<Value>, key: &str) -> Result<Value>;
}

pub trait Controller: Endpoint {
    fn event(&self, value: &Value);
    fn feedback(&self, state: &super::input::InputFeedback) {
        self.event(&serde_json::json!({"action":"session.input","feedback":state}));
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64]>;
    fn input(&self) -> &super::input::InputQueue;
    fn supports_av1(&self) -> bool;
    fn format(&self, width: u32, height: u32, fps: u32, caps: u32, codec: Codec) -> Result<()>;
    /// Return false for backpressure, leaving the access unit intact for retry.
    fn video(&self, bytes: &mut Vec<u8>, time: i64) -> Result<bool>;
    /// Consume a native decoder recovery request once, after losing reference pictures.
    fn take_keyframe_request(&self) -> bool {
        false
    }
    fn audio(&self, bytes: Vec<u8>);
    fn tick(&self) {}
}

pub trait Sharer: Endpoint {
    /// When the Rust registry owns a timed grant, bind revocation to that
    /// session's gate without tearing down the listener or other peer grants.
    fn direct_device(&self) -> Option<&super::device::Device> {
        None
    }
    fn unattended(&self) -> bool;
    /// Opaque SDK callbacks can also decide programmatically. Only adapters
    /// that actually prompt the operator may advertise a pending decision.
    fn interactive_consent(&self) -> bool {
        false
    }
    fn consent(&self, peer: &str, caps: u32, remaining_ms: u32, expires: Option<&mut i64>) -> u32;
    fn prefer_av1(&self) -> bool;
    fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)>;
    fn poll(&self, scratch: &mut Vec<u8>) -> Result<Option<Capture>>;
    /// Wake after publishing capture output; adapters without a signal are polled.
    fn capture_signal(&self) -> Option<Arc<tokio::sync::Notify>> {
        None
    }
    fn keyframe(&self);
    /// None means this capture adapter does not expose live picture controls.
    fn picture_settings(&self) -> Result<Option<PictureSettings>> {
        Ok(None)
    }
    /// Internal automatic adjustment uses active_quality without changing quality=0.
    fn configure(
        &self,
        _config: PictureConfig,
        _active_quality: Option<u32>,
        _allowed: Allowed,
    ) -> Result<()> {
        Err(netgo_domain::Error::Unavailable(
            "remote_capture_unavailable",
        ))
    }
    fn close(&self);
    /// Reuse the same typed event while an interrupted text slice yields to capture.
    fn apply(&self, event: &RemoteInput, allowed: Allowed) -> Result<InputOutcome>;
    /// Coalesce the thread handoff for pointer clicks, wheels and shortcuts.
    /// Text retains interruptible, separately scheduled Unicode slices.
    fn apply_group(&self, events: &[RemoteInput], allowed: Allowed) -> Vec<Result<InputOutcome>> {
        netgo_domain::input::apply_group(events, &*allowed, |event| {
            self.apply(event, allowed.clone())
        })
    }
    /// Completed Unicode scalars in the current text, when the injector reports it.
    fn input_progress(&self) -> Option<usize> {
        None
    }
    fn release(&self) -> Result<()>;
    fn clipboard(&self, set: Option<&str>, allowed: Allowed) -> Result<String>;
}
