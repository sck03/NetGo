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
use std::time::Duration;

enum Packet {
    Video(Vec<u8>, i64),
    Audio(Vec<u8>),
}

pub struct Player {
    tx: SyncSender<Packet>,
    live: Arc<AtomicBool>,
    audio: bool,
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
        let (tx, rx) = mpsc::sync_channel(3);
        let (ready, started) = mpsc::sync_channel(1);
        let running = live.clone();
        std::thread::Builder::new()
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
                while let Ok(packet) = rx.recv() {
                    if !running.load(Ordering::Acquire) {
                        break;
                    }
                    match packet {
                        Packet::Video(data, time) => {
                            if player.video(data, time).is_err() {
                                break;
                            }
                        }
                        Packet::Audio(bytes) => player.audio(bytes),
                    }
                }
            })?;
        started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| decode_error())??;
        Ok(Self {
            tx,
            live,
            audio: caps & CAP_AUDIO != 0,
        })
    }

    pub fn video(&self, data: &mut Vec<u8>, time: i64) -> Result<bool> {
        if data.is_empty() || data.len() > MAX_PICTURE || !self.live.load(Ordering::Acquire) {
            return Err(decode_error());
        }
        match self.tx.try_send(Packet::Video(std::mem::take(data), time)) {
            Ok(()) => Ok(true),
            Err(TrySendError::Full(Packet::Video(bytes, _))) => {
                *data = bytes;
                Ok(false)
            }
            Err(_) => Err(decode_error()),
        }
    }

    pub fn audio(&self, data: Vec<u8>) {
        if self.audio && !data.is_empty() && data.len() <= MAX_PCM && data.len().is_multiple_of(4) {
            let _ = self.tx.try_send(Packet::Audio(data));
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_preserves_the_original_access_unit() {
        let (tx, rx) = mpsc::sync_channel(1);
        let player = Player {
            tx,
            live: Arc::new(AtomicBool::new(true)),
            audio: false,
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
}
