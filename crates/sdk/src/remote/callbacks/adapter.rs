//! The conversion between native C callback records and the safe session engine.
//! The native caller keeps its context alive until run returns. Buffers and
//! authorization callbacks are borrowed for one synchronous invocation only.
use super::*;
use crate::remote::{
    ViewerInput,
    device::Device,
    input,
    ports::{Allowed, Controller, Endpoint, Sharer},
    wire,
};
use netgo_domain::media::{Capture, Codec};
use std::sync::Arc;

struct Native<T, State = ()>(T, State);

impl ClientOptions {
    /// # Safety
    /// The callback table and its context must meet the SDK lifetime and threading contract.
    pub(in crate::remote) unsafe fn adapter(self) -> Result<Arc<dyn Controller>> {
        if self.format.is_none() || self.video.is_none() {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        // SAFETY: the options owner borrows a live queue for create. Clone
        // its state and notifier so run never has to dereference the C handle.
        let queue = unsafe { self.input_queue.as_ref() }
            .ok_or(Error::Invalid("remote_invalid_options"))?
            .clone();
        Ok(Arc::new(Native(
            self,
            ViewerInput {
                queue,
                ..Default::default()
            },
        )))
    }
}

impl HostOptions {
    /// # Safety
    /// The callback table and its context must meet the SDK lifetime and threading contract.
    pub(in crate::remote) unsafe fn adapter(self) -> Result<Arc<dyn Sharer>> {
        unsafe { self.with_registry(None) }
    }

    /// # Safety
    /// Keep the host and registry callback contexts live through host teardown.
    pub(in crate::remote) unsafe fn with_registry(
        self,
        registry: Option<Arc<Device>>,
    ) -> Result<Arc<dyn Sharer>> {
        if self.open.is_none()
            || self.poll.is_none()
            || self.close.is_none()
            || self.active.is_none()
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        Ok(Arc::new(Native(self, registry)))
    }
}

macro_rules! endpoint {
    ($options:ty) => {
        impl<State: Send + Sync> Endpoint for Native<$options, State> {
            fn capabilities(&self) -> u32 {
                self.0.capabilities
            }
            fn active(&self) -> bool {
                self.0
                    .active
                    .is_none_or(|f| unsafe { f(self.0.context) != 0 })
            }
            fn status(&self, code: &str) {
                if let Some(f) = self.0.status {
                    unsafe { f(self.0.context, cstring(code).as_ptr()) }
                }
            }
            fn control(
                &self,
                method: &str,
                path: &str,
                body: Option<Value>,
                key: &str,
            ) -> Result<Value> {
                control(self.0.control, self.0.context, method, path, body, key)
            }
        }
    };
}
endpoint!(ClientOptions);
endpoint!(HostOptions);

impl Controller for Native<ClientOptions, ViewerInput> {
    fn event(&self, value: &Value) {
        if !self.1.forward(value) {
            return;
        }
        if let Some(f) = self.0.event {
            unsafe { f(self.0.context, cstring(&value.to_string()).as_ptr()) }
        }
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64]> {
        let sign = self.0.sign.ok_or(Error::Forbidden)?;
        let mut signature = [0; 64];
        if unsafe {
            sign(
                self.0.context,
                message.as_ptr(),
                message.len(),
                signature.as_mut_ptr(),
            )
        } != 0
        {
            return Err(Error::Forbidden);
        }
        Ok(signature)
    }
    fn input(&self) -> &input::InputQueue {
        &self.1.queue
    }
    fn supports_av1(&self) -> bool {
        self.0.supports_av1 == 1
    }
    fn format(&self, width: u32, height: u32, fps: u32, caps: u32, codec: Codec) -> Result<()> {
        if unsafe {
            self.0.format.expect("validated")(
                self.0.context,
                width,
                height,
                fps,
                caps,
                codec as u32,
            )
        } != 0
        {
            return Err(Error::Unavailable("remote_decoder_unavailable"));
        }
        Ok(())
    }
    fn video(&self, bytes: &mut Vec<u8>, time: i64) -> Result<bool> {
        match unsafe {
            self.0.video.expect("validated")(self.0.context, bytes.as_ptr(), bytes.len(), time)
        } {
            n if n < 0 => Err(Error::Unavailable("remote_decoder_failed")),
            n => Ok(n == 0),
        }
    }
    fn audio(&self, bytes: Vec<u8>) {
        if let Some(f) = self.0.audio {
            unsafe { f(self.0.context, bytes.as_ptr(), bytes.len()) };
        }
    }
    fn tick(&self) {
        if let Some(f) = self.0.tick {
            unsafe { f(self.0.context) }
        }
    }
}

unsafe extern "C" fn active(context: *mut c_void) -> i32 {
    let allowed = unsafe { &*context.cast::<Allowed>() };
    i32::from(allowed())
}

impl Sharer for Native<HostOptions, Option<Arc<Device>>> {
    fn direct_device(&self) -> Option<&Device> {
        self.1.as_deref()
    }
    fn unattended(&self) -> bool {
        self.0.unattended != 0
    }
    fn consent(&self, peer: &str, caps: u32, remaining_ms: u32, expires: Option<&mut i64>) -> u32 {
        self.0.consent.map_or(0, |f| unsafe {
            f(
                self.0.context,
                cstring(peer).as_ptr(),
                caps,
                remaining_ms,
                expires.map_or(std::ptr::null_mut(), |p| p),
            )
        })
    }
    fn prefer_av1(&self) -> bool {
        self.0.prefer_av1 == 1
    }
    fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)> {
        let (mut w, mut h, mut fps) = (0, 0, 0);
        if unsafe {
            self.0.open.expect("validated")(
                self.0.context,
                caps,
                codec as u32,
                &mut w,
                &mut h,
                &mut fps,
            )
        } != 0
        {
            return Err(Error::Unavailable("remote_capture_unavailable"));
        }
        Ok((w, h, fps))
    }
    fn poll(&self, scratch: &mut Vec<u8>) -> Result<Option<Capture>> {
        scratch.resize(wire::MAX_PICTURE, 0);
        let (mut kind, mut len) = (0, 0);
        let status = unsafe {
            self.0.poll.expect("validated")(
                self.0.context,
                &mut kind,
                scratch.as_mut_ptr(),
                scratch.len(),
                &mut len,
            )
        };
        if status != 0 || len > scratch.len() {
            return Err(Error::Unavailable("remote_capture_unavailable"));
        }
        if len == 0 {
            return Ok(None);
        }
        let data = &scratch[..len];
        Ok(Some(match kind {
            wire::CAPTURE_VIDEO => Capture::Video(data.to_vec()),
            wire::AUDIO => Capture::Audio(data.to_vec()),
            wire::ACCEPTED => {
                let (w, h, fps) =
                    crate::remote::engine::video_dimensions(&serde_json::from_slice(data)?)?;
                Capture::Format(w, h, fps, None)
            }
            _ => return Err(Error::Invalid("remote_invalid_media")),
        }))
    }
    fn keyframe(&self) {
        if let Some(f) = self.0.request_keyframe {
            unsafe { f(self.0.context) };
        }
    }
    fn close(&self) {
        unsafe { self.0.close.expect("validated")(self.0.context) }
    }
    fn apply(
        &self,
        event: &netgo_domain::RemoteInput,
        allowed: Allowed,
    ) -> Result<netgo_domain::InputOutcome> {
        let f = self
            .0
            .input
            .ok_or(Error::Unavailable("remote_input_unsupported"))?;
        let text = cstring(&serde_json::to_string(event)?);
        match unsafe {
            f(
                self.0.context,
                text.as_ptr(),
                text.as_bytes().len(),
                Some(active),
                std::ptr::from_ref(&allowed).cast_mut().cast(),
            )
        } {
            0 => Ok(netgo_domain::InputOutcome::Applied),
            2 => Ok(netgo_domain::InputOutcome::Pending),
            1 => Err(Error::Unavailable("remote_input_unsupported")),
            4 => Ok(netgo_domain::InputOutcome::Ignored),
            _ => Err(Error::Unavailable("remote_input_interrupted")),
        }
    }
    fn release(&self) -> Result<()> {
        if self.0.input.is_none() {
            return Ok(());
        }
        match self.apply(&netgo_domain::RemoteInput::Release, Arc::new(|| true))? {
            netgo_domain::InputOutcome::Applied => Ok(()),
            _ => Err(Error::Unavailable("remote_input_unavailable")),
        }
    }
    fn clipboard(&self, set: Option<&str>, allowed: Allowed) -> Result<String> {
        let f = self
            .0
            .clipboard
            .ok_or(Error::Unavailable("remote_clipboard_unavailable"))?;
        let text = set.unwrap_or_default();
        let mut output = vec![0; input::TEXT_LIMIT];
        let mut len = 0;
        let status = unsafe {
            f(
                self.0.context,
                i32::from(set.is_none()),
                text.as_ptr().cast(),
                text.len(),
                output.as_mut_ptr().cast(),
                output.len(),
                &mut len,
                Some(active),
                std::ptr::from_ref(&allowed).cast_mut().cast(),
            )
        };
        if status != 0 || len > output.len() {
            return Err(Error::Unavailable("remote_clipboard_failed"));
        }
        output.truncate(len);
        String::from_utf8(output).map_err(|_| Error::Invalid("invalid_utf8"))
    }
}
