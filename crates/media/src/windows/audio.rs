use super::*;
use netgo_domain::media::MAX_PCM;
use std::collections::VecDeque;
use windows::Win32::{
    Media::Audio::*,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
};

struct Stream(IAudioClient);
impl Stream {
    fn new(loopback: bool) -> WinResult<Self> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_INPROC_SERVER, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 192_000,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if loopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
            Ok(Self(client))
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Stop();
        }
    }
}

pub(super) struct Recorder {
    reader: IAudioCaptureClient,
    stream: Stream,
    started: bool,
    packets: VecDeque<Vec<u8>>,
}
impl Recorder {
    pub fn new() -> WinResult<Self> {
        let stream = Stream::new(true)?;
        let reader = unsafe { stream.0.GetService()? };
        Ok(Self {
            reader,
            stream,
            started: false,
            packets: VecDeque::new(),
        })
    }
    pub fn poll(&mut self) -> WinResult<Option<Vec<u8>>> {
        unsafe {
            if !self.started {
                self.stream.0.Start()?;
                self.started = true;
            }
            if self.packets.is_empty() && self.reader.GetNextPacketSize()? > 0 {
                let (mut bytes, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.reader
                    .GetBuffer(&mut bytes, &mut frames, &mut flags, None, None)?;
                let len = frames as usize * 4;
                for offset in (0..len).step_by(MAX_PCM) {
                    let mut packet = vec![0; MAX_PCM.min(len - offset)];
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !bytes.is_null() {
                        std::ptr::copy_nonoverlapping(
                            bytes.add(offset),
                            packet.as_mut_ptr(),
                            packet.len(),
                        );
                    }
                    if self.packets.len() == 5 {
                        self.packets.pop_front();
                    }
                    self.packets.push_back(packet);
                }
                self.reader.ReleaseBuffer(frames)?;
            }
        }
        Ok(self.packets.pop_front())
    }
}

pub(super) struct Player {
    writer: IAudioRenderClient,
    stream: Stream,
    capacity: u32,
    started: bool,
}
impl Player {
    pub fn new() -> WinResult<Self> {
        let stream = Stream::new(false)?;
        let (writer, capacity) = unsafe { (stream.0.GetService()?, stream.0.GetBufferSize()?) };
        Ok(Self {
            writer,
            stream,
            capacity,
            started: false,
        })
    }
    pub fn play(&mut self, data: &[u8]) -> WinResult<()> {
        unsafe {
            let frames = data.len() as u32 / 4;
            if frames
                > self
                    .capacity
                    .saturating_sub(self.stream.0.GetCurrentPadding()?)
            {
                return Ok(());
            }
            let out = self.writer.GetBuffer(frames)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), out, data.len());
            self.writer.ReleaseBuffer(frames, 0)?;
            if !self.started {
                self.stream.0.Start()?;
                self.started = true;
            }
        }
        Ok(())
    }
}
