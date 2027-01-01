//! Keep decoding off the session loop, with bounded latency and explicit retry.
use super::*;
use crate::worker::Worker;
use netgo_domain::media::{MAX_PCM, MAX_PICTURE};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender, TrySendError},
};
use std::time::Duration;

struct Video(Vec<u8>, i64);

pub struct Player {
    video: Option<SyncSender<Video>>,
    live: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    worker: Option<Worker>,
}

struct Audio {
    sender: Option<SyncSender<Vec<u8>>>,
    live: Arc<AtomicBool>,
    worker: Option<Worker>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        self.sender = None;
        self.worker = None;
    }
}

/// Session-scoped audio, independent of video decoder replacements.
/// A dropped or muted output retires its queue and device together.
#[derive(Default)]
pub struct AudioOutput(Option<Audio>);

impl AudioOutput {
    pub fn available(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|audio| audio.live.load(Ordering::Acquire))
    }

    pub fn push(&mut self, data: Vec<u8>) -> Result<()> {
        if data.is_empty() || data.len() > MAX_PCM || !data.len().is_multiple_of(4) {
            return Err(Error::Invalid("remote_invalid_media"));
        }
        if self.0.is_none() {
            self.0 = Some(Audio::start()?);
        }
        let tx = self
            .0
            .as_ref()
            .and_then(|audio| audio.sender.as_ref())
            .ok_or(Error::Unavailable("remote_audio_unavailable"))?;
        match tx.try_send(data) {
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Disconnected(_)) => {
                Err(Error::Unavailable("remote_audio_unavailable"))
            }
        }
    }

    pub fn mute(&mut self) {
        self.0 = None;
    }
}

impl Audio {
    fn start() -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(3);
        let live = Arc::new(AtomicBool::new(true));
        let running = live.clone();
        let worker = Worker::spawn("netgo-audio-play", move || {
            let _guard = WorkerGuard(running.clone());
            if !running.load(Ordering::Acquire) {
                return;
            }
            let Ok(mut player) = platform::AudioPlayer::new() else {
                return;
            };
            while let Ok(packet) = rx.recv() {
                if !running.load(Ordering::Acquire) || player.play(packet).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self {
            sender: Some(tx),
            live,
            worker: Some(worker),
        })
    }
}

impl Player {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        codec: Codec,
        output: impl Fn(Frame) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Result<Self> {
        if !netgo_domain::media::valid_format(width, height, fps) {
            return Err(Error::Invalid("remote_invalid_format"));
        }
        let format = Format {
            width,
            height,
            fps,
            codec,
            bitrate: 0,
        };
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        let frame_bytes = (width * height * 4) as usize;
        let sink: Sink = Arc::new(move |frame| {
            if active.load(Ordering::Acquire)
                && frame.width == width
                && frame.height == height
                && frame.bytes.len() == frame_bytes
            {
                output(frame)
                    .filter(|buf| buf.len() == frame_bytes && buf.capacity() == frame_bytes)
            } else {
                None
            }
        });
        let (tx, rx) = mpsc::sync_channel::<Video>(3);
        let (ready, started) = mpsc::sync_channel(1);
        let running = live.clone();
        let keyframe = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let recovery = keyframe.clone();
        let decoder = Worker::spawn("netgo-decode", move || {
            let _guard = WorkerGuard(running.clone());
            let mut player = match platform::Viewer::new(format, sink) {
                Ok(player) => player,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            if ready.send(Ok(())).is_err() {
                return;
            }
            while let Ok(Video(data, time)) = rx.recv() {
                if !running.load(Ordering::Acquire) {
                    break;
                }
                if player.video(data, time).is_err() {
                    break;
                }
                #[cfg(windows)]
                if player.take_keyframe_request() {
                    recovery.store(true, Ordering::Release);
                }
            }
        })?;
        if let Err(error) = started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| decode_error())
            .and_then(|result| result)
        {
            // A native initializer cannot be cancelled. Close its queue and
            // suppress callbacks; it will release its own objects on return.
            live.store(false, Ordering::Release);
            return Err(error);
        }
        Ok(Self {
            video: Some(tx),
            live,
            keyframe,
            worker: Some(decoder),
        })
    }

    pub fn video(&self, data: &mut Vec<u8>, time: i64) -> Result<bool> {
        if data.is_empty() || data.len() > MAX_PICTURE || !self.live.load(Ordering::Acquire) {
            return Err(decode_error());
        }
        let tx = self.video.as_ref().ok_or_else(decode_error)?;
        match tx.try_send(Video(std::mem::take(data), time)) {
            Ok(()) => Ok(true),
            Err(TrySendError::Full(Video(bytes, _))) => {
                *data = bytes;
                Ok(false)
            }
            Err(_) => Err(decode_error()),
        }
    }

    pub fn take_keyframe_request(&self) -> bool {
        self.keyframe.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        self.video = None;
        // Native objects remain on their creating threads. Retiring those
        // owners must not stall permission events or the next session.
        self.worker = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_preserves_the_original_access_unit() {
        let (tx, rx) = mpsc::sync_channel(1);
        let player = Player {
            video: Some(tx),
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            worker: None,
        };
        let mut data = vec![1, 2, 3];
        assert!(player.video(&mut data, 0).unwrap());
        assert!(data.is_empty());
        data.push(9);
        let ptr = data.as_ptr();
        assert!(!player.video(&mut data, 1).unwrap());
        assert_eq!(data, [9]);
        assert_eq!(data.as_ptr(), ptr);
        rx.recv().unwrap();
        assert!(player.video(&mut data, 1).unwrap());
    }

    #[test]
    fn full_audio_queue_does_not_consume_video_capacity() {
        let (video, pictures) = mpsc::sync_channel(1);
        let (audio, sound) = mpsc::sync_channel(1);
        let player = Player {
            video: Some(video),
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            worker: None,
        };
        let mut output = AudioOutput(Some(Audio {
            sender: Some(audio),
            live: Arc::new(AtomicBool::new(true)),
            worker: None,
        }));
        output.push(vec![0; 4]).unwrap();
        output.push(vec![1; 4]).unwrap();
        let mut picture = vec![7];
        assert!(player.video(&mut picture, 1).unwrap());
        assert_eq!(pictures.recv().unwrap().0, [7]);
        assert_eq!(sound.recv().unwrap(), [0; 4]);
        assert!(sound.try_recv().is_err());
        drop(sound);
        assert!(output.push(vec![2; 4]).is_err());
    }

    #[test]
    fn muting_discards_pending_sound_and_preserves_video() {
        let (video, pictures) = mpsc::sync_channel(1);
        let (sender, sound) = mpsc::sync_channel(3);
        let live = Arc::new(AtomicBool::new(true));
        let running = live.clone();
        // The native owner must observe revocation before consuming any queued
        // packet, including packets accepted just before the permission event.
        let (release, released) = mpsc::channel();
        let worker = Worker::spawn("mute-test", move || {
            while running.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            assert_eq!(sound.try_iter().count(), 3);
            release.send(()).unwrap();
        })
        .unwrap();
        let player = Player {
            video: Some(video),
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            worker: None,
        };
        let mut output = AudioOutput(Some(Audio {
            sender: Some(sender),
            live,
            worker: Some(worker),
        }));
        for n in 0..3 {
            output.push(vec![n; 4]).unwrap();
        }
        output.mute();
        released.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(output.0.is_none());
        let mut picture = vec![7];
        assert!(player.video(&mut picture, 1).unwrap());
        assert_eq!(pictures.recv().unwrap().0, [7]);
        output.mute();
    }

    #[test]
    fn muting_does_not_wait_for_a_blocked_native_owner() {
        let (unblock, blocked) = mpsc::channel();
        let (entered, ready) = mpsc::channel();
        let worker = Worker::spawn("blocked-audio-test", move || {
            entered.send(()).unwrap();
            blocked.recv().unwrap();
        })
        .unwrap();
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let running = live.clone();
        let mut output = AudioOutput(Some(Audio {
            sender: None,
            live,
            worker: Some(worker),
        }));
        let (muted, done) = mpsc::channel();
        let caller = std::thread::spawn(move || {
            output.mute();
            muted.send(()).unwrap();
        });
        let result = done.recv_timeout(Duration::from_secs(2));
        // Always unblock the test owner, even if synchronous joining regresses.
        unblock.send(()).unwrap();
        caller.join().unwrap();
        result.expect("mute waited for the native owner");
        assert!(!running.load(Ordering::Acquire));
    }

    #[test]
    fn drop_closes_the_queue_and_retires_the_owner() {
        let (video, pictures) = mpsc::sync_channel::<Video>(1);
        let finished = Arc::new(AtomicBool::new(false));
        let done = finished.clone();
        let worker = Worker::spawn("drop-test", move || {
            assert!(pictures.recv().is_err());
            done.store(true, Ordering::Release);
        })
        .unwrap();
        drop(Player {
            video: Some(video),
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            worker: Some(worker),
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !finished.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }
}
