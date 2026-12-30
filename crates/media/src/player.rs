//! Keep decoding off the session loop, with bounded latency and explicit retry.
use super::*;
use netgo_domain::{
    CAP_AUDIO,
    media::{MAX_PCM, MAX_PICTURE},
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender, TrySendError},
};
use std::thread::JoinHandle;
use std::time::Duration;

struct Video(Vec<u8>, i64);

pub struct Player {
    video: Option<SyncSender<Video>>,
    audio: Option<SyncSender<Vec<u8>>>,
    live: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Player {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        caps: u32,
        codec: Codec,
        output: impl Fn(Frame) + Send + Sync + 'static,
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
        let sink: Sink = Arc::new(move |frame| {
            if active.load(Ordering::Acquire)
                && frame.width == width
                && frame.height == height
                && frame.bytes.len() == (width * height * 4) as usize
            {
                output(frame);
            }
        });
        let (tx, rx) = mpsc::sync_channel::<Video>(3);
        let (ready, started) = mpsc::sync_channel(1);
        let running = live.clone();
        let keyframe = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let recovery = keyframe.clone();
        let decoder = std::thread::Builder::new()
            .name("netgo-decode".into())
            .spawn(move || {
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
        let mut player = Self {
            video: Some(tx),
            audio: None,
            live,
            keyframe,
            workers: vec![decoder],
        };
        if caps & CAP_AUDIO != 0 {
            player.start_audio();
        }
        Ok(player)
    }

    fn start_audio(&mut self) {
        let (tx, rx) = mpsc::sync_channel(3);
        let running = self.live.clone();
        let worker = std::thread::Builder::new()
            .name("netgo-audio-play".into())
            .spawn(move || {
                // Open the device only when authorized sound actually arrives.
                let Ok(first) = rx.recv() else { return };
                if !running.load(Ordering::Acquire) {
                    return;
                }
                let Ok(mut player) = platform::AudioPlayer::new() else {
                    return;
                };
                let mut packet = first;
                loop {
                    if !running.load(Ordering::Acquire) || player.play(packet).is_err() {
                        break;
                    }
                    let Ok(next) = rx.recv() else { break };
                    packet = next;
                }
            });
        // Audio is optional: a missing device or worker must not end video.
        if let Ok(worker) = worker {
            self.audio = Some(tx);
            self.workers.push(worker);
        }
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

    pub fn audio(&self, data: Vec<u8>) {
        if self.live.load(Ordering::Acquire)
            && !data.is_empty()
            && data.len() <= MAX_PCM
            && data.len().is_multiple_of(4)
            && let Some(tx) = &self.audio
        {
            let _ = tx.try_send(data);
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
        self.audio = None;
        // Wake both receivers before joining. Native objects are destroyed on
        // their creating threads, including after decoding/playback errors.
        for worker in self.workers.drain(..) {
            if worker.thread().id() != std::thread::current().id() {
                let _ = worker.join();
            }
        }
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
            audio: None,
            workers: Vec::new(),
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
            audio: Some(audio),
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            workers: Vec::new(),
        };
        player.audio(vec![0; 4]);
        player.audio(vec![1; 4]);
        let mut picture = vec![7];
        assert!(player.video(&mut picture, 1).unwrap());
        assert_eq!(pictures.recv().unwrap().0, [7]);
        assert_eq!(sound.recv().unwrap(), [0; 4]);
        assert!(sound.try_recv().is_err());
    }

    #[test]
    fn drop_closes_the_queue_and_joins_the_owner() {
        let (video, pictures) = mpsc::sync_channel::<Video>(1);
        let finished = Arc::new(AtomicBool::new(false));
        let done = finished.clone();
        let worker = std::thread::spawn(move || {
            assert!(pictures.recv().is_err());
            done.store(true, Ordering::Release);
        });
        drop(Player {
            video: Some(video),
            audio: None,
            live: Arc::new(AtomicBool::new(true)),
            keyframe: Arc::new(AtomicBool::new(false)),
            workers: vec![worker],
        });
        assert!(finished.load(Ordering::Acquire));
    }
}
