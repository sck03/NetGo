//! H.264 over Annex B. VideoToolbox expects and produces four-byte AVCC lengths.
use super::*;
use block2::RcBlock;
use netgo_domain::media::{MAX_PICTURE, avcc};
use objc2_core_foundation::*;
use objc2_core_media::*;
use objc2_core_video::*;
use objc2_video_toolbox::*;
use std::{
    ptr::{self, NonNull},
    sync::mpsc::{self, Receiver, TryRecvError},
};

const START: [u8; 4] = [0, 0, 0, 1];

fn annex_b(sample: &CMSampleBuffer) -> Option<Vec<u8>> {
    // SAFETY: copy both compressed bytes and parameter sets while the sample is alive.
    unsafe {
        let block = sample.data_buffer()?;
        let len = block.data_length();
        if !(5..=MAX_PICTURE).contains(&len) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        if block.copy_data_bytes(0, len, NonNull::from(bytes.as_mut_slice()).cast()) != 0 {
            return None;
        }
        let mut offset = 0;
        let mut idr = false;
        while offset < len {
            let header = bytes.get_mut(offset..offset + 4)?;
            let n = u32::from_be_bytes(header.as_ref().try_into().ok()?) as usize;
            if n == 0 || n > len - offset - 4 {
                return None;
            }
            header.copy_from_slice(&START);
            idr |= bytes[offset + 4] & 31 == 5;
            offset += 4 + n;
        }
        if !idr {
            return Some(bytes);
        }
        let desc = sample.format_description()?;
        let mut prefix = Vec::new();
        for index in 0..2 {
            let (mut ptr, mut size, mut nal) = (ptr::null(), 0, 0);
            if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                &desc,
                index,
                &mut ptr,
                &mut size,
                ptr::null_mut(),
                &mut nal,
            ) != 0
                || ptr.is_null()
                || nal != 4
                || size == 0
                || size > MAX_PICTURE.saturating_sub(prefix.len() + len + 4)
            {
                return None;
            }
            prefix.extend_from_slice(&START);
            prefix.extend_from_slice(std::slice::from_raw_parts(ptr, size));
        }
        prefix.extend(bytes);
        Some(prefix)
    }
}

type Encoded = RcBlock<dyn Fn(i32, VTEncodeInfoFlags, *mut CMSampleBuffer)>;
pub(super) struct Encoder {
    session: CFRetained<VTCompressionSession>,
    handler: Encoded,
    pictures: Receiver<Option<Vec<u8>>>,
    fps: i32,
    pending: usize,
    index: i64,
}
impl Encoder {
    pub fn new(format: Format) -> Result<Self> {
        let (tx, pictures) = mpsc::sync_channel(2);
        let handler: Encoded = RcBlock::new(
            move |status: i32, _: VTEncodeInfoFlags, buffer: *mut CMSampleBuffer| {
                let frame = if status == 0 {
                    unsafe { buffer.as_ref() }.and_then(annex_b)
                } else {
                    None
                };
                let _ = tx.try_send(frame);
            },
        );
        // SAFETY: the session is retained by this object. The output block
        // only captures an owned channel, never an address into this object.
        unsafe {
            let mut raw = ptr::null_mut();
            if VTCompressionSession::create(
                None,
                format.width as i32,
                format.height as i32,
                kCMVideoCodecType_H264,
                None,
                None,
                None,
                None,
                ptr::null_mut(),
                NonNull::from(&mut raw),
            ) != 0
            {
                return Err(capture_error());
            }
            let session = CFRetained::from_raw(NonNull::new(raw).ok_or_else(capture_error)?);
            let encoder = Self {
                session,
                handler,
                pictures,
                fps: format.fps as i32,
                pending: 0,
                index: 0,
            };
            let set = |key: &CFString, value: &CFType| {
                if VTSessionSetProperty(&encoder.session, key, Some(value)) == 0 {
                    Ok(())
                } else {
                    Err(capture_error())
                }
            };
            set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(true))?;
            set(
                kVTCompressionPropertyKey_AllowFrameReordering,
                CFBoolean::new(false),
            )?;
            set(
                kVTCompressionPropertyKey_ProfileLevel,
                kVTProfileLevel_H264_Baseline_AutoLevel,
            )?;
            set(
                kVTCompressionPropertyKey_AverageBitRate,
                &CFNumber::new_i32(format.bitrate as i32),
            )?;
            set(
                kVTCompressionPropertyKey_ExpectedFrameRate,
                &CFNumber::new_i32(encoder.fps),
            )?;
            set(
                kVTCompressionPropertyKey_MaxKeyFrameInterval,
                &CFNumber::new_i32(encoder.fps),
            )?;
            if encoder.session.prepare_to_encode_frames() != 0 {
                return Err(capture_error());
            }
            Ok(encoder)
        }
    }
    pub fn writable(&self) -> bool {
        self.pending < 2
    }
    pub fn drain(&mut self) -> Result<Option<Capture>> {
        match self.pictures.try_recv() {
            Ok(Some(data)) => {
                self.pending -= 1;
                Ok(Some(Capture::Video(data)))
            }
            Err(TryRecvError::Empty) => Ok(None),
            _ => Err(capture_error()),
        }
    }
    pub fn submit(&mut self, image: &CVImageBuffer, keyframe: bool) -> Result<()> {
        unsafe {
            let properties = keyframe.then(|| {
                CFDictionary::from_slices(
                    &[kVTEncodeFrameOptionKey_ForceKeyFrame],
                    &[CFBoolean::new(true)],
                )
            });
            let result = self.session.encode_frame_with_output_handler(
                image,
                CMTime::new(self.index, self.fps),
                CMTime::new(1, self.fps),
                properties.as_ref().map(|p| p.as_opaque()),
                ptr::null_mut(),
                RcBlock::as_ptr(&self.handler),
            );
            if result != 0 {
                return Err(capture_error());
            }
            self.index += 1;
            self.pending += 1;
        }
        Ok(())
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            self.session.invalidate();
        }
    }
}

struct Session {
    decoder: CFRetained<VTDecompressionSession>,
    description: CFRetained<CMFormatDescription>,
    sets: [Vec<u8>; 2],
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            self.decoder.invalidate();
        }
    }
}
impl Session {
    fn new(sps: &[u8], pps: &[u8], format: Format) -> Result<Self> {
        // SAFETY: each array has two entries. Core Media copies the parameter
        // sets, and the destination dictionary is retained by VideoToolbox.
        unsafe {
            let mut ptrs = [NonNull::from(sps).cast(), NonNull::from(pps).cast()];
            let mut sizes = [sps.len(), pps.len()];
            let mut desc = ptr::null();
            if CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                2,
                NonNull::from(&mut ptrs[0]),
                NonNull::from(&mut sizes[0]),
                4,
                NonNull::from(&mut desc),
            ) != 0
            {
                return Err(decode_error());
            }
            let description =
                CFRetained::from_raw(NonNull::new(desc.cast_mut()).ok_or_else(decode_error)?);
            let size = CMVideoFormatDescriptionGetDimensions(&description);
            if (size.width as u32, size.height as u32) != (format.width, format.height) {
                return Err(decode_error());
            }
            let bgra = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
            let attrs = CFDictionary::from_slices(&[kCVPixelBufferPixelFormatTypeKey], &[&*bgra]);
            let mut raw = ptr::null_mut();
            if VTDecompressionSession::create(
                None,
                &description,
                None,
                Some(attrs.as_opaque()),
                ptr::null(),
                NonNull::from(&mut raw),
            ) != 0
            {
                return Err(decode_error());
            }
            let decoder = CFRetained::from_raw(NonNull::new(raw).ok_or_else(decode_error)?);
            Ok(Self {
                decoder,
                description,
                sets: [sps.to_vec(), pps.to_vec()],
            })
        }
    }
}
type Decoded = RcBlock<dyn Fn(i32, VTDecodeInfoFlags, *mut CVImageBuffer, CMTime, CMTime)>;
pub(super) struct Decoder {
    format: Format,
    session: Option<Session>,
    bytes: Vec<u8>,
    handler: Decoded,
    failed: Arc<std::sync::atomic::AtomicBool>,
}
impl Decoder {
    pub fn new(format: Format, sink: Sink) -> Self {
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let error = failed.clone();
        let handler: Decoded = RcBlock::new(
            move |status: i32,
                  _: VTDecodeInfoFlags,
                  image: *mut CVImageBuffer,
                  _: CMTime,
                  _: CMTime| {
                if status == 0
                    && let Some(frame) =
                        unsafe { image.as_ref() }.and_then(|i| buffers::bgra(i, format))
                {
                    sink(frame);
                } else {
                    error.store(true, std::sync::atomic::Ordering::Release);
                }
            },
        );
        Self {
            format,
            session: None,
            bytes: Vec::new(),
            handler,
            failed,
        }
    }
    pub fn submit(&mut self, data: &[u8], time: i64) -> Result<()> {
        let (sps, pps) = avcc(data, &mut self.bytes).ok_or_else(decode_error)?;
        if !sps.is_empty()
            && self
                .session
                .as_ref()
                .is_none_or(|s| s.sets[0] != sps || s.sets[1] != pps)
        {
            self.session = Some(Session::new(sps, pps, self.format)?);
            self.session = Some(Session::new(sps, pps, self.format)?);
        }
        let session = self.session.as_ref().ok_or_else(decode_error)?;
        let sample = buffers::sample(&self.bytes, &session.description, time, self.format.fps)?;
        // Empty flags request synchronous output. No borrowed image escapes the handler.
        let result = unsafe {
            session.decoder.decode_frame_with_output_handler(
                &sample,
                VTDecodeFrameFlags::empty(),
                ptr::null_mut(),
                RcBlock::as_ptr(&self.handler),
            )
        };
        if result != 0 || self.failed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(decode_error());
        }
        Ok(())
    }
}
