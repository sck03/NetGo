//! Native ABI adapters around the safe, shared remote session runtime.
// Android consumes only the JNI viewer. Do not link the C host and its
// device registry into either APK. Other targets keep the complete public ABI.
#[cfg(any(not(target_os = "android"), test))]
pub mod callbacks;
#[cfg(any(not(target_os = "android"), test))]
pub mod ffi;
pub use netgo_core::remote::input;
#[cfg(any(not(target_os = "android"), test))]
pub use netgo_core::remote::{device, engine, files, ports, wire};
use std::sync::atomic::{AtomicBool, Ordering};

/// Each viewer gets fresh feedback state, even if its native queue is reused.
#[derive(Default)]
pub(crate) struct ViewerInput {
    pub(crate) queue: input::InputQueue,
    move_confirmed: AtomicBool,
}

impl ViewerInput {
    pub(crate) fn forward(&self, event: &serde_json::Value) -> bool {
        if event["action"] != "input" || event["type"] != "move" {
            return true;
        }
        // Avoid a JSON round trip and a platform main-thread dispatch for
        // every hover. An error makes the next successful move visible again.
        if !event["error"].is_null() || event["skipped"] == true || event["ignored"] == true {
            self.move_confirmed.store(false, Ordering::Relaxed);
            return true;
        }
        event["done"] == true && !self.move_confirmed.swap(true, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests;
