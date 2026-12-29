//! AV1 low-overhead temporal units (AV1 spec §5) for real-time, single-layer
//! Main 8-bit 4:2:0. Keep the original OBUs and inspect only their headers.
struct Unit<'a> {
    data: &'a [u8],
    sequence: Option<(&'a [u8], [u8; 4])>,
    keyframe: bool,
}

fn parse(mut data: &[u8], dimensions: Option<(u32, u32)>) -> Option<Unit<'_>> {
    if data.len() > super::MAX_PICTURE {
        return None;
    }
    let original_len = data.len();
    let mut unit = Unit {
        data,
        sequence: None,
        keyframe: false,
    };
    let mut header = false;
    let mut picture = false;
    while !data.is_empty() {
        let start = data;
        let (&tag, rest) = data.split_first()?;
        // A size field is mandatory. Reject reserved bits and nonzero layer IDs.
        if tag & 0x83 != 2 {
            return None;
        }
        data = if tag & 4 != 0 {
            rest.strip_prefix(&[0])?
        } else {
            rest
        };
        let mut size = 0_u64;
        for index in 0..8 {
            let (&byte, rest) = data.split_first()?;
            data = rest;
            size |= u64::from(byte & 127) << (index * 7);
            if byte & 128 == 0 {
                break;
            }
            if index == 7 {
                return None;
            }
        }
        let (payload, rest) = data.split_at_checked(usize::try_from(size).ok()?)?;
        data = rest;
        match (tag >> 3) & 15 {
            1 if !header
                && unit.sequence.is_none()
                && payload.len() <= 1024
                && payload.first()? & 0xf8 == 0 =>
            {
                let prefix = configuration(payload, dimensions)?;
                unit.sequence = Some((&start[..start.len() - data.len()], prefix));
            }
            2 if start.len() == original_len && payload.is_empty() => {
                unit.data = data;
            }
            3 | 6 if !header => {
                // show_existing_frame=0, frame_type=KEY_FRAME, show_frame=1
                unit.keyframe = payload.first()? & 0xf0 == 0x10;
                header = true;
                picture = (tag >> 3) & 15 == 6;
            }
            4 if header && !payload.is_empty() => picture = true,
            5 | 15 => {}
            _ => return None,
        }
    }
    picture.then_some(unit)
}

pub(super) fn random_access(data: &[u8]) -> bool {
    parse(data, None).is_some_and(|unit| unit.keyframe && unit.sequence.is_some())
}

/// Inspect each temporal unit before forwarding it to a decoder. A new
/// sequence header can also arrive outside a recovery frame.
pub fn inspect(data: &[u8], width: u32, height: u32) -> Option<bool> {
    let unit = parse(data, Some((width, height)))?;
    Some(unit.keyframe && unit.sequence.is_some())
}

/// Core Media expects a sample without the temporal delimiter and a separate
/// AV1CodecConfigurationRecord (AV1-ISOBMFF §2.3) on sequence changes.
pub fn sample<'a>(
    bytes: &'a [u8],
    width: u32,
    height: u32,
    config: &mut Vec<u8>,
) -> Option<&'a [u8]> {
    let unit = parse(bytes, Some((width, height)))?;
    config.clear();
    if let Some((obu, prefix)) = unit.sequence {
        config.extend_from_slice(&prefix);
        config.extend_from_slice(obu);
    }
    Some(unit.data)
}

struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn read(&mut self, n: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..n {
            value = (value << 1) | u32::from((self.0.get(self.1 / 8)? >> (7 - self.1 % 8)) & 1);
            self.1 += 1;
        }
        Some(value)
    }
    fn flag(&mut self) -> Option<bool> {
        Some(self.read(1)? != 0)
    }
    fn skip(&mut self, n: u32) -> Option<()> {
        self.1 += n as usize;
        (self.1 <= self.0.len() * 8).then_some(())
    }
}

// sequence_header_obu for profile 0, still_picture=0 (already checked above).
fn configuration(payload: &[u8], dimensions: Option<(u32, u32)>) -> Option<[u8; 4]> {
    let mut bits = Bits(payload, 5);
    let mut buffer_bits = 0;
    if bits.flag()? {
        bits.skip(64)?; // timing_info
        if bits.flag()? {
            let mut zeros = 0;
            while !bits.flag()? {
                zeros += 1;
                if zeros > 32 {
                    return None;
                }
            }
            if zeros != 32 {
                bits.skip(zeros)?;
            }
        }
        if bits.flag()? {
            buffer_bits = bits.read(5)? + 1;
            bits.skip(42)?; // decoder_model_info
        }
    }
    let initial_delay = bits.flag()?;
    let mut first_level = 0;
    let mut first_tier = 0;
    for i in 0..=bits.read(5)? {
        bits.skip(12)?;
        let level = bits.read(5)?;
        let tier = if level > 7 { bits.read(1)? } else { 0 };
        if i == 0 {
            first_level = level as u8;
            first_tier = tier as u8;
        }
        if buffer_bits != 0 && bits.flag()? {
            bits.skip(2 * buffer_bits + 1)?;
        }
        if initial_delay && bits.flag()? {
            bits.skip(4)?;
        }
    }
    let w = bits.read(4)? + 1;
    let h = bits.read(4)? + 1;
    let (width, height) = (bits.read(w)? + 1, bits.read(h)? + 1);
    if !super::valid_format(width, height, 1)
        || dimensions.is_some_and(|expected| expected != (width, height))
    {
        return None;
    }
    if bits.flag()? {
        bits.skip(7)?;
    } // frame IDs
    bits.skip(7)?; // superblock, filter and inter prediction flags
    let order_hint = bits.flag()?;
    if order_hint {
        bits.skip(2)?;
    }
    let screen_content = bits.flag()? || bits.flag()?;
    if screen_content && !bits.flag()? {
        bits.skip(1)?;
    }
    if order_hint {
        bits.skip(3)?;
    }
    bits.skip(3)?; // superres, CDEF, restoration
    if bits.flag()? || bits.flag()? {
        return None;
    } // high bit depth or monochrome
    if bits.flag()? && bits.read(24)? == 0x010d00 {
        return None;
    } // RGB
    bits.skip(1)?; // color range
    let position = bits.read(2)? as u8;
    bits.skip(2)?; // separate_uv_delta_q and film grain
    if position == 3 || !bits.flag()? {
        return None;
    } // trailing one bit
    Some([0x81, first_level, first_tier << 7 | 0x0c | position, 0])
}
