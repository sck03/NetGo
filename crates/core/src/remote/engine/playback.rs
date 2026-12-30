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
    decoder_resets: u8,
    fallback_at: Option<u64>,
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
            decoder_resets: 0,
            fallback_at: None,
            format,
            last_timestamp: -1,
        }
    }

    pub(super) fn reconfigure(&mut self, format: VideoFormat) {
        if format.codec != self.format.codec {
            self.fallback_at = None;
            self.blocked_since = None;
        }
        self.format = format;
        self.picture = wire::Picture::default();
        self.reset();
    }

    pub(super) fn accepts_codec(&self, codec: Codec) -> bool {
        codec == self.format.codec
            || (self.fallback_at.is_some()
                && self.format.codec == Codec::Av1
                && codec == Codec::H264)
    }

    pub(super) fn awaiting_fallback(&self, codec: Codec) -> bool {
        self.fallback_at.is_some() && codec == self.format.codec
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
        if self.fallback_at.is_some() {
            return self.check_deadline(now);
        }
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
        // Android converts 100 ns ticks to whole microseconds.
        self.last_timestamp = (now as i64 * 10000).max(self.last_timestamp + 10);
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
        if let Some(at) = self.fallback_at {
            return if now.saturating_sub(at) >= 5000 {
                Err(Error::Unavailable("remote_decoder_failed"))
            } else {
                Ok(())
            };
        }
        if self
            .blocked_since
            .is_some_and(|at| now.saturating_sub(at) >= 2200)
        {
            return Err(Error::Unavailable("remote_decoder_backpressure"));
        }
        Ok(())
    }

    pub(super) fn decoder_failed(
        &mut self,
        options: &dyn Controller,
        control: &mpsc::Sender<Message>,
        caps: u32,
        now: u64,
    ) -> Result<()> {
        // Retain the budget across format callbacks and successful frames. A
        // broken native decoder cannot keep a session in a restart loop.
        let bit = self.format.codec as u8;
        if self.decoder_resets & bit == 0 {
            self.decoder_resets |= bit;
            let format = self.format;
            let restored = tokio::task::block_in_place(|| {
                options.format(format.width, format.height, format.fps, caps, format.codec)
            });
            if restored.is_ok() {
                self.blocked_since.get_or_insert(now);
                self.recover_decoder(control, now);
                return Ok(());
            }
        }
        if self.format.codec != Codec::Av1 || self.fallback_at.is_some() {
            return Err(Error::Unavailable("remote_decoder_failed"));
        }
        control
            .try_send(Message {
                kind: wire::DECODER_READY,
                body: vec![0],
            })
            .map_err(|_| Error::Unavailable("remote_control_timeout"))?;
        self.reset();
        self.fallback_at = Some(now);
        Ok(())
    }

    pub(super) fn decode(
        &mut self,
        options: &dyn Controller,
        channels: &Channels,
        caps: u32,
    ) -> Result<()> {
        let now = crate::clock::millis();
        self.check_deadline(now)?;
        if options.take_keyframe_request() {
            self.recover_decoder(&channels.urgent, now);
        }
        let Some(Frame { bytes, timestamp }) = self.frames.front_mut() else {
            return Ok(());
        };
        let length = bytes.len();
        let accepted = match tokio::task::block_in_place(|| options.video(bytes, *timestamp)) {
            Ok(accepted) => accepted,
            Err(Error::Unavailable("remote_decoder_failed")) => {
                return self.decoder_failed(options, &channels.urgent, caps, now);
            }
            Err(error) => return Err(error),
        };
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
        if self.fallback_at.is_some() {
            return Ok(());
        }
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

    #[derive(Default)]
    struct Decoder(Mutex<Vec<(u32, Codec)>>);

    impl Endpoint for Decoder {
        fn capabilities(&self) -> u32 {
            CAP_VIEW
        }
        fn active(&self) -> bool {
            true
        }
        fn status(&self, _: &str) {}
        fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
            unreachable!()
        }
    }

    impl Controller for Decoder {
        fn event(&self, _: &Value) {}
        fn sign(&self, _: &[u8]) -> Result<[u8; 64]> {
            unreachable!()
        }
        fn input(&self) -> &input::InputQueue {
            unreachable!()
        }
        fn supports_av1(&self) -> bool {
            true
        }
        fn format(&self, _: u32, _: u32, _: u32, caps: u32, codec: Codec) -> Result<()> {
            self.0.lock().unwrap().push((caps, codec));
            Ok(())
        }
        fn video(&self, _: &mut Vec<u8>, _: i64) -> Result<bool> {
            unreachable!()
        }
        fn audio(&self, _: Vec<u8>) {}
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn decoder_restarts_are_bounded_and_av1_falls_back_once() {
        let (tx, mut rx) = mpsc::channel(8);
        let decoder = Decoder::default();
        let av1 = VideoFormat::new(640, 360, 30, Codec::Av1).unwrap();
        let h264 = VideoFormat::new(640, 360, 30, Codec::H264).unwrap();
        let mut player = Playback::new(0, av1);
        assert!(!player.accepts_codec(Codec::H264));
        player.blocked_since = Some(5);
        player.decoder_failed(&decoder, &tx, CAP_VIEW, 10).unwrap();
        assert_eq!(rx.try_recv().unwrap().kind, wire::KEYFRAME);
        assert_eq!(player.blocked_since, Some(5));
        // A format update and healthy consumption must not replenish recovery.
        player.reconfigure(av1);
        player.blocked_since = None;
        player.decoder_failed(&decoder, &tx, CAP_VIEW, 20).unwrap();
        let failed = rx.try_recv().unwrap();
        assert_eq!(failed.kind, wire::DECODER_READY);
        assert_eq!(failed.body, [0]);
        assert!(player.accepts_codec(Codec::H264));
        assert!(player.awaiting_fallback(Codec::Av1));
        // Discard old fragments without allocating another compressed picture.
        player.enqueue(&[0; 9], &tx, 21).unwrap();
        assert!(player.frames.is_empty());
        assert!(player.check_deadline(5019).is_ok());
        assert!(player.check_deadline(5020).is_err());
        player.reconfigure(h264);
        assert!(!player.accepts_codec(Codec::Av1));
        assert!(!player.awaiting_fallback(Codec::H264));
        player
            .decoder_failed(&decoder, &tx, CAP_VIEW, 5030)
            .unwrap();
        player.reconfigure(h264);
        assert!(
            player
                .decoder_failed(&decoder, &tx, CAP_VIEW, 5040)
                .is_err()
        );
        assert_eq!(
            *decoder.0.lock().unwrap(),
            [(CAP_VIEW, Codec::Av1), (CAP_VIEW, Codec::H264)]
        );
        while let Ok(message) = rx.try_recv() {
            assert_eq!(message.kind, wire::KEYFRAME);
        }
    }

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
    fn display_change_keeps_the_new_frame_distinct_at_microsecond_precision() {
        let (tx, _rx) = mpsc::channel(1);
        let format = VideoFormat::new(640, 360, 30, Codec::H264).unwrap();
        let mut player = Playback::new(0, format);
        let idr = vec![0, 0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x65];
        player.push(idr.clone(), &tx, 25).unwrap();
        let old_us = player.frames[0].timestamp / 10;
        player.reconfigure(format);
        player.push(idr, &tx, 25).unwrap();
        assert_eq!(player.frames.len(), 1);
        assert!(player.frames[0].timestamp / 10 > old_us);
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
        assert!(player.frames[0].timestamp / 10 < player.frames[1].timestamp / 10);
        assert_eq!(player.blocked_since, Some(5));
    }
}
