//! ScreenCaptureKit audio is 48 kHz Float32. Packetize it as stereo S16LE.
//! AudioQueue owns four reusable output buffers. Never wait behind stale sound.
use super::*;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use netgo_domain::media::MAX_PCM;
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::*;
use std::{
    ptr::{self, NonNull},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc::SyncSender,
    },
};

#[repr(C)]
struct Stereo {
    count: u32,
    buffers: [AudioBuffer; 2],
}

pub(super) struct Recorder {
    samples: Vec<u8>,
    packets: SyncSender<Vec<u8>>,
}

impl Recorder {
    pub fn new(packets: SyncSender<Vec<u8>>) -> Self {
        Self {
            samples: Vec::with_capacity(MAX_PCM),
            packets,
        }
    }
    pub fn record(&mut self, sample: &CMSampleBuffer) -> Option<()> {
        // SAFETY: a two-channel AudioBufferList, with the backing block retained
        // until all samples are copied. No pointers are saved across callbacks.
        unsafe {
            let description = sample.format_description()?;
            let stream =
                CMAudioFormatDescriptionGetStreamBasicDescription(&description).as_ref()?;
            if stream.mSampleRate != 48000.
                || stream.mChannelsPerFrame != 2
                || stream.mBitsPerChannel != 32
                || stream.mFormatID != kAudioFormatLinearPCM
                || stream.mFormatFlags & kAudioFormatFlagIsFloat == 0
                || stream.mFormatFlags & kAudioFormatFlagIsBigEndian != 0
            {
                return None;
            }
            let frames = usize::try_from(sample.num_samples())
                .ok()
                .filter(|n| *n <= 8192)?;
            let mut list: Stereo = std::mem::zeroed();
            let mut block = ptr::null_mut();
            if sample.audio_buffer_list_with_retained_block_buffer(
                ptr::null_mut(),
                ptr::from_mut(&mut list).cast(),
                size_of::<Stereo>(),
                None,
                None,
                0,
                &mut block,
            ) != 0
            {
                return None;
            }
            let _block = CFRetained::from_raw(NonNull::new(block)?);
            let separate = stream.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
            let channels = if separate { 1 } else { 2 };
            if list.count != 2 / channels
                || list.buffers[..list.count as usize].iter().any(|b| {
                    b.mData.is_null()
                        || b.mNumberChannels != channels
                        || (b.mDataByteSize as usize) < frames * channels as usize * 4
                })
            {
                return None;
            }
            for i in 0..frames {
                for ch in 0..2 {
                    let (plane, index) = if separate { (ch, i) } else { (0, i * 2 + ch) };
                    let v = list.buffers[plane]
                        .mData
                        .cast::<f32>()
                        .add(index)
                        .read_unaligned();
                    self.samples
                        .extend_from_slice(&((v * 32768.) as i16).to_le_bytes());
                }
                if self.samples.len() == MAX_PCM {
                    let packet = std::mem::replace(&mut self.samples, Vec::with_capacity(MAX_PCM));
                    let _ = self.packets.try_send(packet);
                }
            }
        }
        Some(())
    }
}

pub(super) struct Player {
    queue: AudioQueueRef,
    buffers: [AudioQueueBufferRef; 4],
    available: Arc<AtomicU8>,
    started: bool,
}

fn unavailable() -> Error {
    Error::Unavailable("remote_audio_unavailable")
}

impl Player {
    pub fn new() -> Result<Self> {
        let mut format = AudioStreamBasicDescription {
            mSampleRate: 48000.,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 16,
            mReserved: 0,
        };
        let available = Arc::new(AtomicU8::new(0xf));
        let pool = available.clone();
        let handler = RcBlock::new(move |_: AudioQueueRef, buffer: AudioQueueBufferRef| {
            // AudioQueue returns a buffer only when it is writable again.
            if let Some(buffer) = unsafe { buffer.as_ref() } {
                pool.fetch_or(buffer.mUserData.addr() as u8, Ordering::Release);
            }
        });
        let callback = DispatchQueue::new("org.netgo.sound", None);
        // SAFETY: AudioQueue copies the output block, retains its queue and
        // frees the allocated buffers when synchronously disposed.
        unsafe {
            let mut queue = ptr::null_mut();
            if AudioQueueNewOutputWithDispatchQueue(
                NonNull::from(&mut queue),
                NonNull::from(&mut format),
                0,
                &callback,
                RcBlock::as_ptr(&handler),
            ) != 0
                || queue.is_null()
            {
                return Err(unavailable());
            }
            let mut player = Self {
                queue,
                buffers: [ptr::null_mut(); 4],
                available,
                started: false,
            };
            for (index, slot) in player.buffers.iter_mut().enumerate() {
                if AudioQueueAllocateBuffer(queue, MAX_PCM as u32, NonNull::from(&mut *slot)) != 0 {
                    return Err(unavailable());
                }
                slot.as_mut().ok_or_else(unavailable)?.mUserData =
                    ptr::without_provenance_mut(1 << index);
            }
            Ok(player)
        }
    }
    pub fn play(&mut self, packet: &[u8]) -> Result<()> {
        let index = self.available.load(Ordering::Acquire).trailing_zeros() as usize;
        let Some(&raw) = self.buffers.get(index) else {
            return Ok(());
        };
        self.available.fetch_and(!(1 << index), Ordering::AcqRel);
        // SAFETY: one producer, exclusive ownership until enqueue succeeds.
        unsafe {
            let buffer = raw.as_mut().ok_or_else(unavailable)?;
            if packet.len() > buffer.mAudioDataBytesCapacity as usize {
                return Err(unavailable());
            }
            ptr::copy_nonoverlapping(
                packet.as_ptr(),
                buffer.mAudioData.as_ptr().cast(),
                packet.len(),
            );
            buffer.mAudioDataByteSize = packet.len() as u32;
            if AudioQueueEnqueueBuffer(self.queue, raw, 0, ptr::null()) != 0 {
                return Err(unavailable());
            }
            if !self.started {
                if AudioQueueStart(self.queue, ptr::null()) != 0 {
                    return Err(unavailable());
                }
                self.started = true;
            }
        }
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            AudioQueueDispose(self.queue, true);
        }
    }
}
