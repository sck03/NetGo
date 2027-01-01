//! Single-consumer handoff from the native decoder to its GPUI window.
//! A slow or hidden window keeps at most one pending frame.
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

use netgo_media::Frame;

#[derive(Default)]
struct Pending {
    generation: u64,
    frame: Option<Frame>,
    target: Option<u64>,
    marker: Option<u64>,
    display: Option<u64>,
}

pub struct Frames {
    pending: Mutex<Pending>,
    changed: watch::Sender<()>,
}

impl Default for Frames {
    fn default() -> Self {
        Self {
            pending: Mutex::default(),
            changed: watch::channel(()).0,
        }
    }
}

impl Frames {
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn request_display(&self, target: Option<u64>) {
        let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        slot.target = target;
    }
    pub fn switching(&self) -> bool {
        self.pending.lock().map_or(true, |s| s.target.is_some())
    }
    pub(super) fn mark_display(&self, id: u64) {
        let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        slot.marker = Some(id);
    }
    pub fn take(&self) -> Option<Frame> {
        let mut slot = self.pending.lock().ok()?;
        let frame = slot.frame.take()?;
        if slot.target.is_some() && slot.target != slot.display {
            drop(slot);
            return None;
        }
        slot.target = None;
        Some(frame)
    }

    /// Retire old pixels and bind the display marker to this decoder only.
    /// A decoder reset on the same stream keeps its display identity.
    pub(super) fn decoder(self: Arc<Self>) -> impl Fn(Frame) -> Option<Vec<u8>> {
        let (generation, retired) = {
            let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(id) = slot.marker.take() {
                slot.display = Some(id);
            }
            slot.generation = slot.generation.wrapping_add(1);
            (slot.generation, slot.frame.take())
        };
        drop(retired);
        move |frame| {
            // Return only pixels superseded in this generation. A frame taken
            // by GPUI has a different owner and is never available for reuse.
            let replaced = {
                let mut slot = self.pending.lock().ok()?;
                if slot.generation != generation {
                    return None;
                }
                slot.frame.replace(frame)
            };
            if replaced.is_none() {
                self.changed.send_replace(());
            }
            replaced.map(|frame| frame.bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_replaced_pixels_return_to_the_current_decoder() {
        let frames = Arc::new(Frames::default());
        let send = frames.clone().decoder();
        let frame = |v| Frame {
            width: 1,
            height: 1,
            bytes: vec![v; 4],
        };
        let first = frame(1);
        let ptr = first.bytes.as_ptr();
        assert!(send(first).is_none());
        let mut spare = send(frame(2)).unwrap();
        assert_eq!(spare.as_ptr(), ptr);
        let displayed = frames.take().unwrap();
        spare.fill(9);
        assert_eq!(displayed.bytes, [2; 4]);
        assert!(send(frame(3)).is_none());
        let replaced = frames.clone().decoder();
        assert!(replaced(frame(4)).is_none());
        assert!(send(frame(5)).is_none());
        assert_eq!(frames.take().unwrap().bytes, [4; 4]);
    }

    #[test]
    fn latest_frame_replaces_pending_pixels() {
        let frames = Arc::new(Frames::default());
        let mut changed = frames.subscribe();
        let publish = frames.clone().decoder();
        publish(Frame {
            width: 2,
            height: 1,
            bytes: vec![0; 8],
        });
        assert!(changed.has_changed().unwrap());
        changed.borrow_and_update();
        publish(Frame {
            width: 1,
            height: 2,
            bytes: vec![1, 2, 3, 4, 5, 6, 7, 8],
        });
        let latest = frames.take().unwrap();
        assert_eq!((latest.width, latest.height), (1, 2));
        assert_eq!(latest.bytes, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(frames.take().is_none());
        assert!(!changed.has_changed().unwrap());
    }

    #[test]
    fn retired_decoder_cannot_overwrite_new_video() {
        let frames = Arc::new(Frames::default());
        let frame = |v| Frame {
            width: 1,
            height: 1,
            bytes: vec![v; 4],
        };
        let old = frames.clone().decoder();
        old(frame(1));
        let new = frames.clone().decoder();
        assert!(frames.take().is_none());
        let changed = frames.subscribe();
        old(frame(2));
        assert!(!changed.has_changed().unwrap());
        new(frame(3));
        old(frame(4));
        assert!(changed.has_changed().unwrap());
        assert_eq!(frames.take().unwrap().bytes, [3; 4]);
    }

    #[test]
    fn settings_or_old_pixels_cannot_unlock_a_display_switch() {
        let frames = Arc::new(Frames::default());
        let frame = || Frame {
            width: 1,
            height: 1,
            bytes: vec![0; 4],
        };
        let old = frames.clone().decoder();
        frames.request_display(Some(3));
        frames.mark_display(3);
        old(frame());
        assert!(frames.take().is_none());
        let next = frames.clone().decoder();
        old(frame());
        assert!(frames.switching());
        assert!(frames.take().is_none());
        next(frame());
        assert!(frames.switching());
        assert!(frames.take().is_some());
        assert!(!frames.switching());
        frames.request_display(Some(5));
        frames.request_display(None);
        assert!(!frames.switching());
    }
}
