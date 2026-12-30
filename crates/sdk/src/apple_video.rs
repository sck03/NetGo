//! Borrow the compressed access unit where possible. Only the AVCC conversion
//! needs a picture-sized scratch allocation, reused for the entire format.
use netgo_domain::media::{self, Codec, MAX_PICTURE};

pub struct Video {
    codec: Codec,
    width: u32,
    height: u32,
    scratch: Vec<u8>,
}

#[repr(C)]
pub struct Span {
    pub(super) data: *const u8,
    pub(super) size: usize,
}
impl From<&[u8]> for Span {
    fn from(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            size: bytes.len(),
        }
    }
}
#[repr(C)]
pub struct Sample {
    pub(super) picture: Span,
    pub(super) config: Span,
    pub(super) pps: Span,
}
impl Video {
    fn convert(&mut self, data: &[u8]) -> Option<Sample> {
        let (picture, config, pps) = match self.codec {
            Codec::H264 => {
                let (sps, pps) = media::avcc(data, &mut self.scratch)?;
                (self.scratch.as_slice(), sps, pps)
            }
            Codec::Av1 => {
                let sample = media::av1::sample(data, self.width, self.height, &mut self.scratch)?;
                (sample, self.scratch.as_slice(), &[][..])
            }
        };
        Some(Sample {
            picture: picture.into(),
            config: config.into(),
            pps: pps.into(),
        })
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ng_apple_video_create(codec: u32, width: u32, height: u32) -> *mut Video {
    if !media::valid_format(width, height, 1) {
        return std::ptr::null_mut();
    }
    let codec = match codec {
        value if value == Codec::H264 as u32 => Codec::H264,
        value if value == Codec::Av1 as u32 => Codec::Av1,
        _ => return std::ptr::null_mut(),
    };
    Box::into_raw(Box::new(Video {
        codec,
        width,
        height,
        scratch: Vec::new(),
    }))
}

/// # Safety
/// Supply a uniquely borrowed video handle, readable bytes and writable output.
/// Consume returned spans before releasing the input or reusing the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_apple_video_convert(
    video: *mut Video,
    data: *const u8,
    size: usize,
    out: *mut Sample,
) -> i32 {
    let Some(video) = (unsafe { video.as_mut() }) else {
        return -1;
    };
    if out.is_null() || data.is_null() || !(1..=MAX_PICTURE).contains(&size) {
        return -1;
    }
    let Some(sample) = video.convert(unsafe { std::slice::from_raw_parts(data, size) }) else {
        return -1;
    };
    unsafe {
        out.write(sample);
    }
    0
}

/// # Safety
/// Pass null or the unique live handle after its last sample has been consumed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ng_apple_video_destroy(video: *mut Video) {
    if !video.is_null() {
        drop(unsafe { Box::from_raw(video) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apple_sample_converts_parameter_sets_and_reuses_buffer() {
        assert!(ng_apple_video_create(7, 640, 360).is_null());
        let mut video = Video {
            codec: Codec::H264,
            width: 640,
            height: 360,
            scratch: Vec::new(),
        };
        let packet = [0, 0, 1, 103, 1, 0, 0, 1, 104, 2, 0, 0, 0, 1, 101, 3];
        let s = video.convert(&packet).unwrap();
        assert_eq!((s.config.size, s.pps.size, s.picture.size), (2, 2, 6));
        assert_eq!(video.scratch, [0, 0, 0, 2, 101, 3]);
        let second = video.convert(&[0, 0, 1, 65, 4]).unwrap();
        assert_eq!(s.picture.data, second.picture.data);
        assert_eq!((second.config.size, second.pps.size), (0, 0));
        assert!(video.convert(&packet[5..]).is_none());
        video.codec = Codec::Av1;
        assert!(video.convert(&packet).is_none());
        let sample = video.convert(&[0x12, 0, 0x32, 2, 0x30, 0x55]).unwrap();
        assert_eq!((sample.picture.size, sample.config.size), (4, 0));
    }
}
