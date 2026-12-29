//! Core Video locks and Core Media ownership stay inside the media thread.
use super::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::*;
use objc2_core_video::*;
use std::ptr::{self, NonNull};

struct ReadLock<'a>(&'a CVPixelBuffer);
impl Drop for ReadLock<'_> {
    fn drop(&mut self) {
        unsafe {
            CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags::ReadOnly);
        }
    }
}

fn copy(buffer: &CVPixelBuffer, format: Format, pixel_format: u32, out: &mut [u8]) -> Option<()> {
    let (w, h) = (format.width as usize, format.height as usize);
    if CVPixelBufferGetWidth(buffer) != w
        || CVPixelBufferGetHeight(buffer) != h
        || CVPixelBufferGetPixelFormatType(buffer) != pixel_format
    {
        return None;
    }
    // SAFETY: validate dimensions and copy only visible bytes from locked rows.
    unsafe {
        if CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let _lock = ReadLock(buffer);
        let rows = |src: *mut std::ffi::c_void,
                    stride: usize,
                    dst: &mut [u8],
                    width: usize|
         -> Option<()> {
            if src.is_null() || stride < width {
                return None;
            }
            for (y, row) in dst.chunks_exact_mut(width).enumerate() {
                ptr::copy_nonoverlapping(src.cast::<u8>().add(y * stride), row.as_mut_ptr(), width);
            }
            Some(())
        };
        if pixel_format == kCVPixelFormatType_32BGRA && out.len() == w * h * 4 {
            rows(
                CVPixelBufferGetBaseAddress(buffer),
                CVPixelBufferGetBytesPerRow(buffer),
                out,
                w * 4,
            )
        } else if CVPixelBufferGetPlaneCount(buffer) == 2 && out.len() == w * h * 3 / 2 {
            let (luma, chroma) = out.split_at_mut(w * h);
            for (i, plane) in [luma, chroma].into_iter().enumerate() {
                if CVPixelBufferGetHeightOfPlane(buffer, i) < plane.len() / w {
                    return None;
                }
                rows(
                    CVPixelBufferGetBaseAddressOfPlane(buffer, i),
                    CVPixelBufferGetBytesPerRowOfPlane(buffer, i),
                    plane,
                    w,
                )?;
            }
            Some(())
        } else {
            None
        }
    }
}

pub(super) fn nv12(image: &CVPixelBuffer, format: Format, out: &mut [u8]) -> Result<()> {
    copy(
        image,
        format,
        kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        out,
    )
    .ok_or_else(capture_error)
}

pub(super) fn bgra(image: &CVPixelBuffer, format: Format) -> Option<Frame> {
    let (width, height, _) = format.dimensions();
    let mut bytes = vec![0; (width * height * 4) as usize];
    copy(image, format, kCVPixelFormatType_32BGRA, &mut bytes)?;
    Some(Frame {
        width,
        height,
        bytes,
    })
}

pub(super) fn sample(
    bytes: &[u8],
    description: &CMFormatDescription,
    time: i64,
    fps: u32,
) -> Result<CFRetained<CMSampleBuffer>> {
    // SAFETY: allocate a Core Media-owned block. The sample retains it after
    // this function returns. VideoToolbox may retain the sample in turn.
    unsafe {
        let mut block = ptr::null_mut();
        let len = bytes.len();
        if CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            len,
            None,
            ptr::null(),
            0,
            len,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        ) != 0
        {
            return Err(decode_error());
        }
        let block = CFRetained::from_raw(NonNull::new(block).ok_or_else(decode_error)?);
        if CMBlockBuffer::replace_data_bytes(NonNull::from(bytes).cast(), &block, 0, len) != 0 {
            return Err(decode_error());
        }
        let timing = CMSampleTimingInfo {
            duration: CMTime::new(1, fps as i32),
            presentationTimeStamp: CMTime::new(time, 10_000_000),
            decodeTimeStamp: kCMTimeInvalid,
        };
        let mut sample = ptr::null_mut();
        if CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(description),
            1,
            1,
            &timing,
            1,
            &len,
            NonNull::from(&mut sample),
        ) != 0
        {
            return Err(decode_error());
        }
        Ok(CFRetained::from_raw(
            NonNull::new(sample).ok_or_else(decode_error)?,
        ))
    }
}
