//! Rust adaptors between session ports, desktop state and the media owner.
use super::*;
use netgo_domain::media::{Capture, Codec};
use netgo_media::{Player, Share};

pub(super) struct Adapter {
    context: Arc<Context>,
    caps: u32,
    unattended: bool,
    prefer_av1: bool,
    allow_display_switch: bool,
    share: Option<Share>,
    player: Mutex<Option<Player>>,
}

impl Adapter {
    pub(super) fn viewer(context: Arc<Context>, caps: u32) -> Self {
        Self {
            context,
            caps,
            unattended: false,
            prefer_av1: false,
            allow_display_switch: false,
            share: None,
            player: Mutex::default(),
        }
    }
    pub(super) fn host(
        context: Arc<Context>,
        caps: u32,
        unattended: bool,
        settings: ShareSettings,
    ) -> Result<Self> {
        let weak = Arc::downgrade(&context);
        let share = Share::prepare(
            caps,
            settings.display,
            settings.quality,
            Arc::new(move || {
                weak.upgrade()
                    .is_some_and(|c| !c.stop.load(Ordering::Acquire))
            }),
        )?;
        context
            .state
            .send_modify(|state| state.capabilities = share.capabilities());
        Ok(Self {
            context,
            caps: share.capabilities(),
            unattended,
            prefer_av1: settings.prefer_av1,
            allow_display_switch: settings.allow_display_switch,
            share: Some(share),
            player: Mutex::default(),
        })
    }
    fn request(&self, request: ClientRequest) -> Result<Value> {
        tokio::task::block_in_place(|| {
            netgo_core::runtime().block_on(self.context.runtime.execute_request(request))
        })
    }
    fn share(&self) -> Result<&Share> {
        self.share.as_ref().ok_or(Error::Forbidden)
    }
    fn commit_consent(
        &self,
        code: &str,
        offered: u32,
        choice: Option<(u32, u32)>,
        expires: Option<&mut i64>,
    ) -> Result<u32> {
        let Some((allowed, days)) = choice else {
            return Ok(0);
        };
        if allowed & CAP_VIEW == 0 || allowed & !offered != 0 || !self.active() {
            return Ok(0);
        }
        if days != 0 {
            let Some(expires) = expires.filter(|_| self.context.site.is_none()) else {
                return Ok(0);
            };
            *expires = self.context.runtime.device.remember(code, allowed, days)?;
        }
        Ok(allowed)
    }
}

impl Endpoint for Adapter {
    fn capabilities(&self) -> u32 {
        self.share
            .as_ref()
            .map_or(self.caps, |s| self.caps & s.capabilities())
    }
    fn active(&self) -> bool {
        !self.context.stop.load(Ordering::Acquire) && self.share.as_ref().is_none_or(Share::active)
    }
    fn check_active(&self) -> Result<()> {
        if self.context.stop.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        if let Some(share) = &self.share {
            share.check_active()?;
            let available = share.capabilities();
            if self.context.state.borrow().capabilities & !available == 0 {
                return Ok(());
            }
            self.context.state.send_if_modified(|state| {
                let previous = state.capabilities;
                state.capabilities &= available;
                state.capabilities != previous
            });
        }
        Ok(())
    }
    fn status(&self, code: &str) {
        self.context.state.send_if_modified(|state| {
            if state.status == code {
                return false;
            }
            code.clone_into(&mut state.status);
            true
        });
    }
    fn control(&self, method: &str, path: &str, body: Option<Value>, key: &str) -> Result<Value> {
        let site = self
            .context
            .site
            .as_ref()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        let request = if method == "CONTEXT" {
            ClientRequest::RemoteContext {
                site: site.clone(),
                generation: self.context.site_generation,
            }
        } else {
            ClientRequest::RemoteCommand {
                site: site.clone(),
                generation: self.context.site_generation,
                method: method.into(),
                path: path.into(),
                body,
                idempotency: key.into(),
            }
        };
        let value = self.request(request)?;
        if let Some(code) = value["error"].as_str() {
            return Err(Error::remote(code));
        }
        Ok(value)
    }
}

impl Controller for Adapter {
    fn feedback(&self, input: &InputFeedback) {
        self.context.state.send_if_modified(|state| {
            if state.finished || state.capabilities & CAP_INPUT == 0 || &state.input == input {
                return false;
            }
            state.input.clone_from(input);
            true
        });
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64]> {
        let site = self
            .context
            .site
            .clone()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        let value = self.request(ClientRequest::SignPossession {
            site,
            generation: self.context.site_generation,
            message: crypto::encode(message),
        })?;
        crypto::fixed::<64>(value["signature"].as_str().unwrap_or(""))
    }
    fn input(&self) -> &InputQueue {
        &self.context.input
    }
    fn supports_av1(&self) -> bool {
        netgo_media::supports_av1()
    }
    fn format(&self, width: u32, height: u32, fps: u32, caps: u32, codec: Codec) -> Result<()> {
        let mut player = self.player.lock().map_err(|_| Error::Cancelled)?;
        *player = None;
        *player = Some(Player::new(
            width,
            height,
            fps,
            codec,
            self.context.frames.clone().decoder(),
        )?);
        self.context
            .state
            .send_modify(|state| state.capabilities = caps);
        Ok(())
    }
    fn video(&self, bytes: &mut Vec<u8>, time: i64) -> Result<bool> {
        self.player
            .lock()
            .map_err(|_| Error::Cancelled)?
            .as_ref()
            .ok_or(Error::Cancelled)?
            .video(bytes, time)
    }
    fn take_keyframe_request(&self) -> bool {
        self.player
            .lock()
            .ok()
            .and_then(|player| player.as_ref().map(Player::take_keyframe_request))
            .unwrap_or(false)
    }
    fn audio(&self, bytes: Vec<u8>) {
        self.context.play_audio(Some(bytes));
    }
    fn tick(&self) {
        self.context.play_audio(None);
    }
    fn event(&self, value: &Value) {
        let context = &self.context;
        if value["action"] == "session.display" {
            if let Some(id) = value["display"].as_u64() {
                context.frames.mark_display(id);
            }
            return;
        }
        if value["action"] == "session.configure" && value["error"].is_string() {
            context.frames.request_display(None);
        }
        if value["action"] == "input" {
            // Only the explicit text editor needs a per-request receipt.
            if value["type"] != "text" || !value["id"].is_u64() {
                return;
            }
        }
        if value["action"] == "session.permissions" {
            if let Some(caps) = value["capabilities"].as_u64() {
                context.state.send_modify(|state| {
                    state.input_revoked |=
                        state.capabilities & CAP_INPUT != 0 && caps as u32 & CAP_INPUT == 0;
                    state.capabilities &= caps as u32;
                    if state.capabilities & CAP_INPUT == 0 {
                        state.input = InputFeedback::default();
                    }
                });
                if caps as u32 & CAP_AUDIO == 0 {
                    context.stop_audio();
                }
            }
            return;
        }
        if let Ok(mut pending) = context.events.lock() {
            let progress = |item: &Value| {
                item["action"] == "video.stats"
                    || (item["done"] == false && item["transfer_id"].is_number())
            };
            if (progress(value) || value["transfer_id"].is_number())
                && let Some(index) = pending.iter().rposition(|old| {
                    progress(old)
                        && old["action"] == value["action"]
                        && old["transfer_id"] == value["transfer_id"]
                })
            {
                pending.remove(index);
            }
            if pending.len() >= 128 {
                if let Some(index) = pending.iter().position(progress) {
                    pending.remove(index);
                } else if progress(value) {
                    return;
                } else {
                    pending.pop_front();
                }
            }
            pending.push_back(value.clone());
        }
        context.state.send_modify(|_| {});
    }
}

impl Sharer for Adapter {
    fn direct_device(&self) -> Option<&Device> {
        self.context
            .site
            .is_none()
            .then_some(&self.context.runtime.device)
    }
    fn capture_signal(&self) -> Option<Arc<tokio::sync::Notify>> {
        self.share.as_ref().map(Share::signal)
    }
    fn input_progress(&self) -> Option<usize> {
        self.share.as_ref().and_then(Share::input_progress)
    }
    fn unattended(&self) -> bool {
        self.unattended
    }
    fn interactive_consent(&self) -> bool {
        true
    }
    fn prefer_av1(&self) -> bool {
        self.prefer_av1
    }
    fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)> {
        let format = self.share()?.open(caps, codec)?;
        self.context.state.send_modify(|state| {
            state.capturing = true;
            state.capabilities = caps;
        });
        Ok(format)
    }
    fn poll(&self, _: &mut Vec<u8>) -> Result<Option<Capture>> {
        self.share()?.poll()
    }
    fn keyframe(&self) {
        if let Some(s) = &self.share {
            s.keyframe();
        }
    }
    fn picture_settings(&self) -> Result<Option<netgo_domain::media::PictureSettings>> {
        let mut settings = self.share()?.picture_settings()?;
        settings.can_switch_display &= self.allow_display_switch;
        if !settings.can_switch_display {
            settings.displays.clear();
        }
        Ok(Some(settings))
    }
    fn configure(
        &self,
        config: netgo_domain::media::PictureConfig,
        active_quality: Option<u32>,
        allowed: Allowed,
    ) -> Result<()> {
        if config.display.is_some() && !self.allow_display_switch {
            return Err(Error::Forbidden);
        }
        self.share()?.configure(config, active_quality, allowed)
    }
    fn release(&self) -> Result<()> {
        #[cfg(all(test, windows))]
        if let Some(sink) = self.context.input_sink.get() {
            return sink
                .try_send(netgo_domain::RemoteInput::Release)
                .map_err(|_| Error::Cancelled);
        }
        self.share()?.release()
    }
    fn close(&self) {
        if let Some(s) = &self.share {
            s.close();
            self.context.state.send_if_modified(|state| {
                state.capabilities = self.capabilities();
                std::mem::take(&mut state.capturing)
            });
        }
    }
    fn apply(
        &self,
        event: &netgo_domain::RemoteInput,
        allowed: Allowed,
    ) -> Result<netgo_domain::InputOutcome> {
        // The loopback viewer and host share one desktop. Never feed its
        // synthetic events back into the same window through the OS.
        #[cfg(all(test, windows))]
        if let Some(sink) = self.context.input_sink.get() {
            if !allowed() {
                return Err(Error::Forbidden);
            }
            return sink
                .try_send(event.clone())
                .map(|_| netgo_domain::InputOutcome::Applied)
                .map_err(|_| Error::Cancelled);
        }
        self.share()?.apply(event, allowed)
    }
    fn apply_group(
        &self,
        events: &[netgo_domain::RemoteInput],
        allowed: Allowed,
    ) -> Vec<Result<netgo_domain::InputOutcome>> {
        #[cfg(all(test, windows))]
        if self.context.input_sink.get().is_some() {
            return netgo_domain::input::apply_group(events, &*allowed, |event| {
                self.apply(event, allowed.clone())
            });
        }
        match self.share() {
            Ok(share) => share.apply_group(events, allowed),
            Err(error) => vec![Err(error)],
        }
    }
    fn clipboard(&self, set: Option<&str>, allowed: Allowed) -> Result<String> {
        self.share()?.clipboard(set, allowed)
    }
    fn consent(&self, code: &str, caps: u32, remaining_ms: u32, expires: Option<&mut i64>) -> u32 {
        let context = &self.context;
        let request_id = {
            let Ok(mut access) = context.access.lock() else {
                return 0;
            };
            access.id = access.id.wrapping_add(1);
            access.choice = None;
            access.id
        };
        let until = netgo_core::clock::millis().saturating_add(remaining_ms as u64);
        let mut seconds = 0;
        let choice = loop {
            let left = until.saturating_sub(netgo_core::clock::millis());
            if context.stop.load(Ordering::Acquire) || left == 0 {
                break None;
            }
            let next = left.div_ceil(1000);
            if seconds != next {
                seconds = next;
                context.state.send_modify(|state| {
                    state.consent_error = None;
                    state.consent = Some((request_id, code.into(), caps, seconds));
                });
            }
            let Ok(mut access) = context.access.lock() else {
                break None;
            };
            if context.stop.load(Ordering::Acquire) {
                break None;
            }
            if let Some(decision) = access.choice.take() {
                break Some(decision);
            }
            let wait_ms = left - (next - 1) * 1000;
            if context
                .decision
                .wait_timeout(access, std::time::Duration::from_millis(wait_ms))
                .is_err()
            {
                break None;
            }
        };
        // Dismissing the prompt refreshes the device list. Publish it only
        // after the store has accepted the grant, including on a slow disk.
        let result = self.commit_consent(code, caps, choice, expires);
        context.state.send_modify(|state| {
            state.consent = None;
            state.consent_error = result.as_ref().err().map(|error| match error {
                Error::Capacity("direct_device_limit") => "direct_device_limit",
                _ => "direct_storage_failed",
            });
        });
        result.unwrap_or(0)
    }
}
