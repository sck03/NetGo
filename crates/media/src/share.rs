//! A single owner for the display lease, native capture, input and clipboard.
//! Preparation may show a system picker. No frames leave until open succeeds.
use super::*;
use crate::worker::Worker;
use input::{Input, Keys};
use netgo_domain::{
    CAP_CLIPBOARD, CAP_INPUT, CAP_VIEW, capabilities_valid,
    media::{Capture, PictureConfig, PictureDisplay, PictureSettings},
};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};
use tokio::sync::Notify;

type Command = Box<dyn FnOnce(&mut Session) + Send>;
type Packet = Result<Capture>;

pub struct Share {
    tx: SyncSender<Command>,
    packets: Mutex<Option<Receiver<Packet>>>,
    live: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    signal: Arc<Notify>,
    available: Arc<AtomicU32>,
    _worker: Worker,
}

struct Session {
    host: platform::Host,
    available: Arc<AtomicU32>,
    keys: Keys,
    clipboard: Option<arboard::Clipboard>,
    output: Option<SyncSender<Packet>>,
    pending: Option<Packet>,
    caps: u32,
    quality: u32,
    active_quality: u32,
    codec: Option<Codec>,
    signal: Arc<Notify>,
}

impl Session {
    fn refresh_input(&mut self) {
        #[cfg(target_os = "macos")]
        if self.available.load(Ordering::Acquire) & CAP_INPUT != 0 && !platform::input_allowed() {
            self.available.fetch_and(!CAP_INPUT, Ordering::AcqRel);
            self.caps &= !CAP_INPUT;
            self.keys.revoke(&mut self.host);
            self.signal.notify_one();
        }
    }

    fn apply(
        &mut self,
        event: &Input,
        allowed: &dyn Fn() -> bool,
    ) -> Result<netgo_domain::InputOutcome> {
        self.refresh_input();
        if self.available.load(Ordering::Acquire) & CAP_INPUT == 0 {
            return Err(Error::Unavailable("remote_input_denied"));
        }
        if self.caps & CAP_INPUT == 0 || !self.host.active() {
            return Err(Error::Forbidden);
        }
        let result = self.keys.apply(&mut self.host, event, allowed);
        if result.is_err() {
            self.refresh_input();
        }
        result
    }

    fn close(&mut self) {
        let _ = self.keys.release(&mut self.host);
        self.keys = Keys::default();
        self.output = None;
        self.pending = None;
        self.clipboard = None;
        self.caps = 0;
        self.host.close();
        self.signal.notify_one();
    }
    fn pump(&mut self) -> bool {
        let Some(tx) = &self.output else { return false };
        let packet = self.pending.take().or_else(|| self.host.poll().transpose());
        if let Some(packet) = packet {
            let failed = packet.is_err();
            match tx.try_send(packet) {
                Err(TrySendError::Full(item)) => self.pending = Some(item),
                Err(TrySendError::Disconnected(_)) => self.close(),
                Ok(()) => {
                    self.signal.notify_one();
                    if failed {
                        self.close();
                    }
                }
            }
            return true;
        }
        false
    }
}

/// Native capture stays responsive while active and backs off only when idle.
struct PollCadence(Instant);

impl PollCadence {
    fn delay(&mut self, now: Instant, active: bool) -> Duration {
        if active {
            self.0 = now;
        }
        let idle = now.saturating_duration_since(self.0);
        Duration::from_millis(if idle >= Duration::from_secs(1) {
            16
        } else if idle >= Duration::from_millis(250) {
            8
        } else {
            5
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

impl Share {
    pub fn prepare(caps: u32, display: u64, quality: u32, allowed: Allowed) -> Result<Self> {
        let active_quality = match quality {
            0 => 2,
            1..=4 => quality,
            _ => return Err(Error::Invalid("remote_invalid_options")),
        };
        let (tx, rx) = mpsc::sync_channel::<Command>(8);
        let (ready, started) = mpsc::sync_channel(1);
        let live = Arc::new(AtomicBool::new(true));
        let failure = Arc::new(Mutex::new(None));
        let failed = failure.clone();
        let running = live.clone();
        let available = Arc::new(AtomicU32::new(0));
        let permissions = available.clone();
        let signal = Arc::new(Notify::new());
        let captured = signal.clone();
        let worker = Worker::spawn("netgo-capture", move || {
            let _guard = WorkerGuard(running.clone());
            let (host, actual) =
                match platform::Host::prepare(caps, display, active_quality, &allowed) {
                    Ok(result) => result,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
            permissions.store(actual, Ordering::Release);
            let mut state = Session {
                host,
                available: permissions,
                keys: Keys::default(),
                clipboard: None,
                output: None,
                pending: None,
                caps: 0,
                quality,
                active_quality,
                codec: None,
                signal: captured,
            };
            if !allowed() {
                return;
            }
            if let Err(error) = state.host.check_active() {
                let _ = ready.send(Err(error));
                return;
            }
            if ready.send(Ok(actual)).is_err() {
                return;
            }
            let mut check = Instant::now();
            let mut poll = check;
            let mut cadence = PollCadence(check);
            while running.load(Ordering::Acquire) && allowed() {
                let now = Instant::now();
                if now >= check {
                    state.refresh_input();
                    if let Err(error) = state.host.check_active() {
                        if !matches!(error, Error::Cancelled)
                            && let Ok(mut failure) = failed.lock()
                        {
                            *failure = Some(error.to_string());
                        }
                        break;
                    }
                    check = now + Duration::from_millis(100);
                }
                let deadline = if state.output.is_some() {
                    if now >= poll {
                        let active = state.pump();
                        poll = now + cadence.delay(now, active);
                    }
                    poll.min(check)
                } else {
                    check
                };
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(command) => {
                        command(&mut state);
                        poll = Instant::now();
                        cadence.0 = poll;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
        })?;
        let actual = started
            .recv_timeout(Duration::from_secs(120))
            .map_err(|_| capture_error())??;
        if !capabilities_valid(actual) || actual & !caps != 0 {
            return Err(capture_error());
        }
        Ok(Self {
            tx,
            packets: Mutex::default(),
            live,
            failure,
            signal,
            available,
            _worker: worker,
        })
    }

    pub fn capabilities(&self) -> u32 {
        self.available.load(Ordering::Acquire)
    }
    pub fn signal(&self) -> Arc<Notify> {
        self.signal.clone()
    }
    pub fn active(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub fn check_active(&self) -> Result<()> {
        // The owner stores its reason before WorkerGuard publishes live=false.
        if self.active() {
            Ok(())
        } else {
            Err(self.failure())
        }
    }

    fn failure(&self) -> Error {
        self.failure
            .lock()
            .ok()
            .and_then(|failure| failure.as_ref().map(|code| Error::remote(code)))
            .unwrap_or(Error::Cancelled)
    }

    fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Session) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.check_active()?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Box::new(move |session| {
                let _ = tx.send(f(session));
            }))
            .map_err(|_| capture_error())?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| {
            self.live.store(false, Ordering::Release);
            capture_error()
        })?
    }

    pub fn open(&self, caps: u32, codec: Codec) -> Result<(u32, u32, u32)> {
        if caps & CAP_VIEW == 0 || caps & !self.capabilities() != 0 {
            return Err(Error::Forbidden);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let format = self.call(move |state| {
            if !state.host.active() {
                return Err(Error::Cancelled);
            }
            state.close();
            let format = state.host.open(caps, codec)?;
            state.caps = caps;
            state.codec = Some(codec);
            state.output = Some(tx);
            Ok(format.dimensions())
        })?;
        *self.packets.lock().map_err(|_| capture_error())? = Some(rx);
        Ok(format)
    }

    pub fn poll(&self) -> Result<Option<Capture>> {
        let rx = self.packets.lock().map_err(|_| capture_error())?;
        match rx.as_ref().ok_or_else(capture_error)?.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(_) => Err(match self.failure() {
                Error::Cancelled => capture_error(),
                error => error,
            }),
        }
    }
    pub fn keyframe(&self) {
        let _ = self.tx.try_send(Box::new(|s| {
            if s.output.is_some() {
                s.host.keyframe();
            }
        }));
    }
    pub fn picture_settings(&self) -> Result<PictureSettings> {
        self.call(|state| {
            let display = state.host.display();
            let can_switch_display = state.host.can_switch_display();
            let displays = if can_switch_display {
                platform::displays()?
                    .into_iter()
                    .take(64)
                    .map(|d| PictureDisplay {
                        id: d.id,
                        width: d.width,
                        height: d.height,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Ok(PictureSettings {
                quality: state.quality,
                active_quality: state.active_quality,
                display: display.id,
                can_switch_display,
                displays,
            })
        })
    }
    pub fn configure(
        &self,
        config: PictureConfig,
        active_quality: Option<u32>,
        allowed: Allowed,
    ) -> Result<()> {
        self.call(move |state| {
            if !allowed() || state.caps & CAP_VIEW == 0 {
                return Err(Error::Forbidden);
            }
            if active_quality.is_some() {
                if state.quality != 0 || config.quality.is_some() || config.display.is_some() {
                    return Err(Error::Invalid("remote_invalid_options"));
                }
            } else {
                config.validate()?;
            }
            let quality = config.quality.unwrap_or(state.quality);
            let active = active_quality.unwrap_or_else(|| {
                config
                    .quality
                    .map_or(state.active_quality, |q| if q == 0 { 2 } else { q })
            });
            if !(1..=4).contains(&active) {
                return Err(Error::Invalid("remote_invalid_options"));
            }
            if active != state.active_quality
                || config
                    .display
                    .is_some_and(|id| id != state.host.display().id)
            {
                if active_quality.is_none() {
                    state.keys.release(&mut state.host)?;
                }
                let format = state.host.configure(
                    active,
                    config.display,
                    state.caps,
                    state.codec.ok_or_else(capture_error)?,
                    &allowed,
                )?;
                state.pending = Some(Ok(Capture::Format(
                    format.width,
                    format.height,
                    format.fps,
                    Some(state.host.display().id),
                )));
            }
            state.quality = quality;
            state.active_quality = active;
            Ok(())
        })
    }
    pub fn close(&self) {
        let _ = self.call(|s| {
            s.close();
            Ok(())
        });
        if let Ok(mut rx) = self.packets.lock() {
            *rx = None;
        }
    }
    pub fn apply(&self, event: &Input, allowed: Allowed) -> Result<netgo_domain::InputOutcome> {
        let event = event.clone();
        self.call(move |s| s.apply(&event, &*allowed))
    }
    pub fn apply_group(
        &self,
        events: &[Input],
        allowed: Allowed,
    ) -> Vec<Result<netgo_domain::InputOutcome>> {
        let events = events.to_vec();
        self.call(move |s| {
            Ok(netgo_domain::input::apply_group(
                &events,
                &*allowed,
                |event| s.apply(event, &*allowed),
            ))
        })
        .unwrap_or_else(|error| vec![Err(error)])
    }
    pub fn input_progress(&self) -> Option<usize> {
        self.call(|s| Ok(s.keys.progress())).ok()
    }
    pub fn release(&self) -> Result<()> {
        self.call(|s| {
            s.refresh_input();
            s.keys.release(&mut s.host)
        })
    }
    pub fn clipboard(&self, text: Option<&str>, allowed: Allowed) -> Result<String> {
        let text = text.map(String::from);
        self.call(move |s| {
            if s.caps & CAP_CLIPBOARD == 0 || !allowed() || !s.host.active() {
                return Err(Error::Forbidden);
            }
            let unavailable = |_| Error::Unavailable("remote_clipboard_unavailable");
            if s.clipboard.is_none() {
                s.clipboard = Some(arboard::Clipboard::new().map_err(unavailable)?);
            }
            let clipboard = s.clipboard.as_mut().expect("initialized");
            if !allowed() {
                return Err(Error::Forbidden);
            }
            match text {
                Some(value) => {
                    clipboard.set_text(value).map_err(unavailable)?;
                    Ok(String::new())
                }
                None => clipboard.get_text().map_err(unavailable),
            }
        })
    }
}
impl Drop for Share {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_backoff_is_bounded_and_activity_restores_fast_polling() {
        let start = Instant::now();
        let mut cadence = PollCadence(start);
        for (idle_ms, expected_ms) in [
            (0, 5),
            (249, 5),
            (250, 8),
            (999, 8),
            (1000, 16),
            (60_000, 16),
        ] {
            assert_eq!(
                cadence.delay(start + Duration::from_millis(idle_ms), false),
                Duration::from_millis(expected_ms)
            );
        }
        let active = start + Duration::from_secs(61);
        assert_eq!(cadence.delay(active, true), Duration::from_millis(5));
        assert_eq!(
            cadence.delay(active + Duration::from_millis(249), false),
            Duration::from_millis(5)
        );
    }
}
