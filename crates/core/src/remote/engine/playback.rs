//! Bound decoder latency and memory independently of the size of a session.
use super::*;

struct Frame {
    bytes: Vec<u8>,
    timestamp: i64,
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
    retry_at: Option<tokio::time::Instant>,
    blocked_since: Option<u64>,
    needs_keyframe: bool,
    format: VideoFormat,
    last_timestamp: i64,
}

impl Playback {
    pub(super) fn new(now: u64, format: VideoFormat) -> Self {
        Self {
            picture: wire::Picture::default(),
            frames: VecDeque::new(),
            buffered: 0,
            decoded: 0,
            received: 0,
            recoveries: 0,
            stats_at: now,
            keyframe_at: None,
            retry_at: None,
            blocked_since: None,
            needs_keyframe: true,
            format,
            last_timestamp: -1,
        }
    }

    pub(super) fn reconfigure(&mut self, format: VideoFormat) {
        self.format = format;
        self.picture = wire::Picture::default();
        self.reset();
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.buffered = 0;
        self.retry_at = None;
        self.needs_keyframe = true;
        // Only successful consumption ends backpressure. Eviction must not
        // restart the deadline, even when the next keyframe never arrives.
    }

    fn recover_decoder(&mut self, control: &mpsc::Sender<Message>, now: u64) {
        self.reset();
        self.request_keyframe(control, now);
    }

    fn request_keyframe(&mut self, control: &mpsc::Sender<Message>, now: u64) {
        if self
            .keyframe_at
            .is_some_and(|at| now.saturating_sub(at) < 750)
        {
            return;
        }
        if control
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
        fragment: &[u8],
        control: &mpsc::Sender<Message>,
        now: u64,
    ) -> Result<()> {
        let Some(bytes) = self.picture.accept(fragment)? else {
            return Ok(());
        };
        self.push(bytes, control, now)?;
        self.check_deadline(now)
    }

    fn push(&mut self, bytes: Vec<u8>, control: &mpsc::Sender<Message>, now: u64) -> Result<()> {
        self.received += bytes.len() as u64;
        if self.frames.len() >= 16 || self.buffered + bytes.len() > 2 * wire::MAX_PICTURE {
            self.reset();
        }
        if !self.format.accepts(&bytes, self.needs_keyframe)? {
            self.request_keyframe(control, now);
            return Ok(());
        }
        self.needs_keyframe = false;
        self.buffered += bytes.len();
        // Bursts of several frames can arrive in the same millisecond. Native
        // decoders also use this timestamp to identify retries of the same frame.
        self.last_timestamp = (now as i64 * 10000).max(self.last_timestamp + 1);
        self.frames.push_back(Frame {
            bytes,
            timestamp: self.last_timestamp,
        });
        Ok(())
    }

    pub(super) async fn ready(&self) {
        if self.frames.is_empty() {
            std::future::pending::<()>().await;
        }
        if let Some(at) = self.retry_at {
            tokio::time::sleep_until(at).await;
        }
    }

    fn check_deadline(&self, now: u64) -> Result<()> {
        if self
            .blocked_since
            .is_some_and(|at| now.saturating_sub(at) >= 2200)
        {
            return Err(Error::Unavailable("remote_decoder_backpressure"));
        }
        Ok(())
    }

    pub(super) fn decode(&mut self, options: &dyn Controller, channels: &Channels) -> Result<()> {
        let now = crate::clock::millis();
        self.check_deadline(now)?;
        if options.take_keyframe_request() {
            self.recover_decoder(&channels.urgent, now);
        }
        let Some(Frame { bytes, timestamp }) = self.frames.front_mut() else {
            return Ok(());
        };
        let length = bytes.len();
        let accepted = tokio::task::block_in_place(|| options.video(bytes, *timestamp))?;
        if accepted {
            self.buffered -= length;
            self.frames.pop_front();
            self.decoded += 1;
            self.retry_at = None;
            self.blocked_since = None;
        } else {
            let elapsed = now.saturating_sub(*self.blocked_since.get_or_insert(now));
            // Fast acknowledgement of an asynchronous submit; back off only
            // while the decoder remains busy. No wakeups when playback is idle.
            let delay = if elapsed < 16 { 3 } else { 20 };
            self.retry_at = Some(tokio::time::Instant::now() + Duration::from_millis(delay));
            if elapsed > 100 {
                self.request_keyframe(&channels.urgent, now);
            }
        }
        Ok(())
    }

    pub(super) fn tick(
        &mut self,
        options: &dyn Controller,
        channels: &Channels,
        now: u64,
        rtt: i64,
    ) -> Result<()> {
        self.check_deadline(now)?;
        if options.take_keyframe_request() {
            self.recover_decoder(&channels.urgent, now);
        }
        if self.needs_keyframe {
            self.request_keyframe(&channels.urgent, now);
        }
        let elapsed = now.saturating_sub(self.stats_at);
        if elapsed < 2000 {
            return Ok(());
        }
        let fps = self.decoded * 1000 / elapsed;
        let kbps = self.received * 8 / elapsed;
        let delay = if rtt < 0 {
            "测量中".into()
        } else {
            format!("{rtt} ms")
        };
        let codec = self.format.codec;
        options.event(&json!({
            "action":"video.stats","codec":codec,"submitted_fps":fps,"kbps":kbps,"rtt_ms":rtt,
            "recoveries":self.recoveries,"summary":format!("{} · 提交 {fps} FPS · {delay} · {kbps} kbps",codec.label())
        }));
        self.decoded = 0;
        self.received = 0;
        self.stats_at = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_recovery_discards_dependent_frames_and_requests_a_keyframe() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut player = Playback::new(0, VideoFormat::new(640, 360, 30, Codec::H264).unwrap());
        player.needs_keyframe = false;
        player.push(vec![0, 0, 1, 0x41], &tx, 10).unwrap();
        player.blocked_since = Some(5);
        player.retry_at = Some(tokio::time::Instant::now());
        player.recover_decoder(&tx, 20);
        assert!(player.frames.is_empty());
        assert_eq!(player.buffered, 0);
        assert!(player.retry_at.is_none());
        assert!(player.needs_keyframe);
        assert_eq!(player.blocked_since, Some(5));
        assert_eq!(rx.try_recv().unwrap().kind, wire::KEYFRAME);
        player.push(vec![0, 0, 1, 0x41], &tx, 30).unwrap();
        assert!(player.frames.is_empty());
        assert!(
            rx.try_recv().is_err(),
            "recovery requests must remain rate limited"
        );
        player
            .push(vec![0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x65], &tx, 40)
            .unwrap();
        assert_eq!(player.frames.len(), 1);
        assert!(!player.needs_keyframe);
    }

    #[test]
    fn eviction_waits_for_idr_and_preserves_stall_deadline() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut player = Playback::new(0, VideoFormat::new(640, 360, 30, Codec::H264).unwrap());
        player.needs_keyframe = false;
        player.blocked_since = Some(5);
        for n in 0..60 {
            player.push(vec![0, 0, 1, 0x41], &tx, n * 33).unwrap();
        }
        assert_eq!(rx.try_recv().unwrap().kind, wire::KEYFRAME);
        assert!(player.frames.is_empty());
        assert_eq!(player.buffered, 0);
        assert!(player.check_deadline(2204).is_ok());
        assert!(player.check_deadline(2205).is_err());
        player.push(vec![0, 0, 1, 0x65], &tx, 2100).unwrap();
        assert!(player.frames.is_empty());
        player
            .push(
                vec![0, 0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x65],
                &tx,
                2100,
            )
            .unwrap();
        player.push(vec![0, 0, 1, 0x41], &tx, 2100).unwrap();
        assert_eq!(player.frames.len(), 2);
        assert!(player.frames[0].timestamp < player.frames[1].timestamp);
        assert_eq!(player.blocked_since, Some(5));
    }
}
