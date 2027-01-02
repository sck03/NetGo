//! Exercise native callback adaptation and session control without desktop codecs.
use super::*;
use crate::remote::ports::{Allowed, Endpoint, Sharer};
use netgo_domain::{
    Error, Result,
    media::{Capture, PictureConfig, PictureDisplay, PictureSettings},
};
use std::sync::Arc;

struct CaptureAdapter {
    inner: Arc<dyn Sharer>,
    interactive: bool,
    settings: Mutex<PictureSettings>,
}

pub(super) fn adapter(inner: Arc<dyn Sharer>, interactive: bool) -> Arc<dyn Sharer> {
    Arc::new(CaptureAdapter {
        inner,
        interactive,
        settings: Mutex::new(PictureSettings {
            quality: 2,
            active_quality: 2,
            display: 10,
            can_switch_display: true,
            displays: vec![PictureDisplay {
                id: 10,
                width: 640,
                height: 360,
            }],
        }),
    })
}

impl Endpoint for CaptureAdapter {
    fn capabilities(&self) -> u32 {
        self.inner.capabilities()
    }
    fn active(&self) -> bool {
        self.inner.active()
    }
    fn status(&self, code: &str) {
        self.inner.status(code);
    }
    fn control(&self, method: &str, path: &str, body: Option<Value>, key: &str) -> Result<Value> {
        self.inner.control(method, path, body, key)
    }
}
impl Sharer for CaptureAdapter {
    fn direct_device(&self) -> Option<&crate::remote::device::Device> {
        self.inner.direct_device()
    }
    fn interactive_consent(&self) -> bool {
        self.interactive
    }
    fn unattended(&self) -> bool {
        self.inner.unattended()
    }
    fn consent(&self, peer: &str, caps: u32, remaining: u32, expires: Option<&mut i64>) -> u32 {
        self.inner.consent(peer, caps, remaining, expires)
    }
    fn prefer_av1(&self) -> bool {
        self.inner.prefer_av1()
    }
    fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)> {
        self.inner.open(caps, codec)
    }
    fn poll(&self, scratch: &mut Vec<u8>) -> Result<Option<Capture>> {
        self.inner.poll(scratch)
    }
    fn keyframe(&self) {
        self.inner.keyframe();
    }
    fn close(&self) {
        self.inner.close();
    }
    fn apply(
        &self,
        event: &netgo_domain::RemoteInput,
        allowed: Allowed,
    ) -> Result<netgo_domain::InputOutcome> {
        self.inner.apply(event, allowed)
    }
    fn release(&self) -> Result<()> {
        self.inner.release()
    }
    fn clipboard(&self, text: Option<&str>, allowed: Allowed) -> Result<String> {
        self.inner.clipboard(text, allowed)
    }
    fn picture_settings(&self) -> Result<Option<PictureSettings>> {
        Ok(Some(self.settings.lock().unwrap().clone()))
    }
    fn configure(&self, config: PictureConfig, _: Option<u32>, allowed: Allowed) -> Result<()> {
        if !allowed() {
            return Err(Error::Forbidden);
        }
        if config.quality == Some(4) {
            return Err(Error::Unavailable("remote_capture_unavailable"));
        }
        let mut settings = self.settings.lock().unwrap();
        if let Some(quality) = config.quality {
            settings.quality = quality;
            settings.active_quality = quality.max(1);
        }
        Ok(())
    }
}

pub(super) async fn exercise(viewer: &Viewer, context: &Context) {
    wait(|| {
        context
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["action"] == "session.settings")
    })
    .await;
    viewer
        .command(ViewerCommand::Configure(PictureConfig {
            quality: Some(3),
            display: None,
        }))
        .unwrap();
    wait(|| {
        context
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["action"] == "session.settings" && v["quality"] == 3)
    })
    .await;
    // A stale or forged display id is rejected by the host before reaching capture.
    viewer
        .command(ViewerCommand::Configure(PictureConfig {
            quality: None,
            display: Some(999),
        }))
        .unwrap();
    wait(|| {
        context
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["action"] == "session.configure" && v["error"] == "remote_view_forbidden")
    })
    .await;
    viewer
        .command(ViewerCommand::Configure(PictureConfig {
            quality: Some(4),
            display: None,
        }))
        .unwrap();
    wait(|| {
        context.events.lock().unwrap().iter().any(|v| {
            v["action"] == "session.configure" && v["error"] == "remote_capture_unavailable"
        })
    })
    .await;
    let events = context.events.lock().unwrap();
    let last = events
        .iter()
        .rev()
        .find(|v| v["action"] == "session.settings")
        .unwrap();
    assert_eq!(
        last["quality"], 3,
        "failed configuration preserves the acknowledged setting"
    );
    assert_eq!(last["done"], true);
}
