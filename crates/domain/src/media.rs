//! H.264 Annex B or AV1 low-overhead temporal units and 48 kHz stereo PCM.
//! These limits apply to a single picture or 20 ms audio packet only.
pub const MAX_PICTURE: usize = 4 * 1024 * 1024;
pub const MAX_VIDEO_SIDE: u32 = 8192;
pub const MAX_VIDEO_PIXELS: u32 = 4096 * 2160;
pub const MAX_VIDEO_FPS: u32 = 120;
pub fn valid_format(width: u32, height: u32, fps: u32) -> bool {
    (2..=MAX_VIDEO_SIDE).contains(&width)
        && (2..=MAX_VIDEO_SIDE).contains(&height)
        && width * height <= MAX_VIDEO_PIXELS
        && (1..=MAX_VIDEO_FPS).contains(&fps)
}
pub const MAX_PCM: usize = 48_000 * 2 * 2 / 50;

#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    #[default]
    H264 = 1,
    Av1 = 2,
}
impl Codec {
    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Av1 => "AV1",
        }
    }
    pub fn random_access(self, bytes: &[u8]) -> bool {
        match self {
            Self::H264 => random_access(bytes),
            Self::Av1 => av1::random_access(bytes),
        }
    }
}

pub mod av1;
mod settings;
pub use settings::{PictureConfig, PictureDisplay, PictureSettings};

pub enum Capture {
    Video(Vec<u8>),
    Audio(Vec<u8>),
    /// Display identity travels in the same FIFO as its video, separately
    /// from the settings acknowledgement on the control channel.
    Format(u32, u32, u32, Option<u64>),
}

/// Skip leading zeros, start codes and padding. Avoid allocating a table of offsets.
pub fn nal_units(mut bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    fn start(data: &[u8]) -> Option<usize> {
        data.windows(3).position(|v| v == [0, 0, 1])
    }
    bytes = start(bytes).map_or(&[], |i| &bytes[i + 3..]);
    std::iter::from_fn(move || {
        while !bytes.is_empty() {
            let mut nal = if let Some(i) = start(bytes) {
                let part = &bytes[..i];
                bytes = &bytes[i + 3..];
                part
            } else {
                std::mem::take(&mut bytes)
            };
            while let Some(rest) = nal.strip_suffix(&[0]) {
                nal = rest;
            }
            if !nal.is_empty() {
                return Some(nal);
            }
        }
        None
    })
}

/// Convert one Annex B access unit for Core Media. Reuse the caller's scratch
/// buffer and borrow parameter sets from the input until the format is created.
pub fn avcc<'a>(data: &'a [u8], sample: &mut Vec<u8>) -> Option<(&'a [u8], &'a [u8])> {
    sample.clear();
    let (mut sps, mut pps) = (&[][..], &[][..]);
    let mut picture = false;
    for nal in nal_units(data) {
        match nal[0] & 31 {
            7 if nal.len() <= u16::MAX as usize => sps = nal,
            8 if nal.len() <= u16::MAX as usize => pps = nal,
            7 | 8 => return None,
            1..=6 => {
                picture |= nal[0] & 31 != 6;
                sample.extend_from_slice(&u32::try_from(nal.len()).ok()?.to_be_bytes());
                sample.extend_from_slice(nal);
            }
            _ => {}
        }
    }
    (picture && sps.is_empty() == pps.is_empty()).then_some((sps, pps))
}

/// A new decoder needs both parameter sets before the first IDR slice.
pub fn random_access(bytes: &[u8]) -> bool {
    let mut sets = 0;
    for header in bytes.windows(4) {
        if header[..3] != [0, 0, 1] {
            continue;
        }
        match header[3] & 31 {
            7 => sets |= 1,
            8 => sets |= 2,
            5 => return sets == 3,
            1..=4 => return false,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av1_recovery_needs_a_sequence_header_and_complete_keyframe() {
        // 640x360, profile 0, 8-bit 4:2:0, followed by a minimal frame header.
        let mut picture = [
            0x12, 0, 0x0a, 10, 0, 0, 0, 36, 196, 255, 103, 0, 0, 2, 0x32, 2, 0x10, 1,
        ];
        assert!(Codec::Av1.random_access(&picture));
        assert_eq!(av1::inspect(&picture, 640, 360), Some(true));
        assert_eq!(av1::inspect(&picture, 320, 180), None);
        assert!(!Codec::H264.random_access(&picture));
        for prefix in 0..picture.len() {
            assert!(!Codec::Av1.random_access(&picture[..prefix]));
        }
        assert!(!Codec::Av1.random_access(&picture[14..]));
        picture[16] = 0x30;
        assert_eq!(av1::inspect(&picture, 640, 360), Some(false));
        assert_eq!(av1::inspect(&picture, 320, 180), None);
        picture[12] |= 2; // high_bitdepth
        assert_eq!(av1::inspect(&picture, 640, 360), None);
        assert!(!Codec::Av1.random_access(&[0x0a, 1, 0, 0x32, 1, 0x30]));
        assert!(
            !Codec::Av1.random_access(&[0x0a, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0])
        );
        let mut tiled = picture[..14].to_vec();
        tiled[12] = 0;
        tiled.extend_from_slice(&[0x1a, 1, 0x10, 0x22, 1, 1]);
        assert!(Codec::Av1.random_access(&tiled));
    }

    #[test]
    fn restart_requires_parameter_sets_before_picture() {
        let picture = &[0, 0, 0, 1, 103, 0, 0, 1, 104, 0, 0, 0, 1, 101, 3, 0];
        assert!(random_access(picture));
        assert!(!random_access(&picture[5..]));
        assert_eq!(
            nal_units(picture).collect::<Vec<_>>(),
            [&[103][..], &[104], &[101, 3]]
        );
        assert!(!random_access(&[
            0, 0, 1, 65, 0, 0, 1, 103, 0, 0, 1, 104, 0, 0, 1, 101
        ]));
    }
}
