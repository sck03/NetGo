//! Bound decoder latency and memory independently of the size of a session.
use super::*;

struct Frame {
    bytes: Vec<u8>,
    queued: u64,
}

pub(super) struct Playback {
    picture: wire::Picture,
    frames: VecDeque<Frame>,
    buffered: usize,
    decoded: u64,
    recoveries: u64,
    received: u64,
    stats_at: u64,
    keyframe_at: Option<u64>,
    retry: bool,
}

impl Playback {
    pub(super) fn new(now: u64) -> Self {
        Self {
            picture: wire::Picture::default(),
            frames: VecDeque::new(),
            buffered: 0,
            decoded: 0,
            received: 0,
            recoveries: 0,
            stats_at: now,
            keyframe_at: None,
            retry: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.frames.clear();
        self.buffered = 0;
        self.retry = false;
    }

    fn request_keyframe(&mut self, channels: &Channels, now: u64) {
        if self
            .keyframe_at
            .is_some_and(|at| now.saturating_sub(at) < 750)
        {
            return;
        }
        if channels
            .urgent
            .try_send(Message {
                kind: wire::KEYFRAME,
                body: vec![],
            })
            .is_ok()
        {
            self.recoveries += 1;
            self.keyframe_at = Some(now);
        }
    }

    pub(super) fn enqueue(
        &mut self,
        message: Message,
        channels: &Channels,
        now: u64,
    ) -> Result<()> {
        let bytes = if message.kind == wire::FRAGMENT {
            let Some(bytes) = self.picture.accept(&message.body)? else {
                return Ok(());
            };
            bytes
        } else {
            message.body
        };
        self.received += bytes.len() as u64;
        if self.frames.len() >= 16 || self.buffered + bytes.len() > 8 * 1024 * 1024 {
            self.reset();
            self.request_keyframe(channels, now);
        }
        self.buffered += bytes.len();
        self.frames.push_back(Frame { bytes, queued: now });
        Ok(())
    }

    pub(super) fn ready(&self) -> bool {
        !self.frames.is_empty() && !self.retry
    }

    pub(super) fn decode(&mut self, options: &ClientOptions, channels: &Channels) -> Result<()> {
        let Some(Frame { bytes, queued }) = self.frames.front() else {
            return Ok(());
        };
        let now = crate::clock::millis();
        let elapsed = now.saturating_sub(*queued);
        let result = tokio::task::block_in_place(|| unsafe {
            options.video.expect("validated")(
                options.context,
                bytes.as_ptr(),
                bytes.len(),
                (*queued * 10000) as i64,
            )
        });
        if result == 0 {
            self.buffered -= bytes.len();
            self.frames.pop_front();
            self.decoded += 1;
        } else if result < 0 {
            return Err(Error::Unavailable("remote_decoder_failed"));
        } else if elapsed > 2200 {
            return Err(Error::Unavailable("remote_decoder_backpressure"));
        } else {
            // Wait for a tick instead of spinning on a full native decoder.
            self.retry = true;
            if elapsed > 100 {
                self.request_keyframe(channels, now);
            }
        }
        Ok(())
    }

    pub(super) fn tick(&mut self, options: &ClientOptions, now: u64, rtt: i64) {
        self.retry = false;
        let elapsed = now.saturating_sub(self.stats_at);
        if elapsed < 2000 {
            return;
        }
        let fps = self.decoded * 1000 / elapsed;
        let kbps = self.received * 8 / elapsed;
        let delay = if rtt < 0 {
            "测量中".into()
        } else {
            format!("{rtt} ms")
        };
        options.event(&json!({
            "action":"video.stats","fps":fps,"kbps":kbps,"rtt_ms":rtt,
            "recoveries":self.recoveries,"summary":format!("{fps} FPS · {delay} · {kbps} kbps")
        }));
        self.decoded = 0;
        self.received = 0;
        self.stats_at = now;
    }
}
