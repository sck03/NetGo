//! Realtime AV1 for Windows and macOS. The context is owned by a single
//! capture or playback thread. No borrowed libaom storage crosses a call.
use super::*;
use libaom_sys::*;
use netgo_domain::media::MAX_PICTURE;
use std::{mem, ptr};
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix};

struct Context(Box<aom_codec_ctx_t>);
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: only successfully initialized contexts enter this type.
        unsafe {
            aom_codec_destroy(&mut *self.0);
        }
    }
}

fn threads() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4) as u32)
}

pub(super) struct Encoder {
    context: Context,
    config: Box<aom_codec_enc_cfg_t>,
    index: i64,
}
impl Encoder {
    pub fn new(format: Format) -> Result<Self> {
        // SAFETY: the zeroed C structs have no references or Rust enums.
        // Keep the configuration and the initialized context at stable addresses.
        unsafe {
            let mut raw = Box::new(mem::zeroed());
            let mut config: Box<aom_codec_enc_cfg_t> = Box::new(mem::zeroed());
            let iface = aom_codec_av1_cx();
            if aom_codec_enc_config_default(iface, &mut *config, AOM_USAGE_REALTIME) != AOM_CODEC_OK
            {
                return Err(capture_error());
            }
            config.g_w = format.width;
            config.g_h = format.height;
            config.g_threads = threads();
            config.g_lag_in_frames = 0;
            config.g_timebase.num = 1;
            config.g_timebase.den = format.fps as i32;
            config.rc_end_usage = AOM_CBR;
            config.rc_target_bitrate = format.bitrate / 1000;
            config.rc_dropframe_thresh = 0;
            config.kf_max_dist = format.fps;
            if aom_codec_enc_init_ver(
                &mut *raw,
                iface,
                &*config,
                0,
                AOM_ENCODER_ABI_VERSION as i32,
            ) != AOM_CODEC_OK
            {
                return Err(capture_error());
            }
            let mut context = Context(raw);
            let ctx = &mut *context.0;
            // The varargs controls must match each AOM_CTRL_USE_TYPE in aomcx.h.
            if aom_codec_control(ctx, AOME_SET_CPUUSED as i32, 10_i32) != AOM_CODEC_OK
                || aom_codec_control(ctx, AV1E_SET_ROW_MT as i32, 1_u32) != AOM_CODEC_OK
                || aom_codec_control(ctx, AV1E_SET_TUNE_CONTENT as i32, AOM_CONTENT_SCREEN as i32)
                    != AOM_CODEC_OK
                || aom_codec_control(
                    ctx,
                    AV1E_SET_COLOR_PRIMARIES as i32,
                    AOM_CICP_CP_BT_709 as i32,
                ) != AOM_CODEC_OK
                || aom_codec_control(
                    ctx,
                    AV1E_SET_TRANSFER_CHARACTERISTICS as i32,
                    AOM_CICP_TC_BT_709 as i32,
                ) != AOM_CODEC_OK
                || aom_codec_control(
                    ctx,
                    AV1E_SET_MATRIX_COEFFICIENTS as i32,
                    AOM_CICP_MC_BT_709 as i32,
                ) != AOM_CODEC_OK
            {
                return Err(capture_error());
            }
            Ok(Self {
                context,
                config,
                index: 0,
            })
        }
    }

    pub fn encode(&mut self, nv12: &mut [u8], keyframe: bool) -> Result<Vec<u8>> {
        let (w, h) = (self.config.g_w, self.config.g_h);
        if nv12.len() != (w * h * 3 / 2) as usize {
            return Err(capture_error());
        }
        let ctx = &mut *self.context.0;
        // SAFETY: capture dimensions are even, the planes are tightly packed.
        // aom_img_wrap borrows both the stack descriptor and caller's storage.
        unsafe {
            let mut image = mem::zeroed();
            if aom_img_wrap(&mut image, AOM_IMG_FMT_NV12, w, h, 1, nv12.as_mut_ptr()).is_null() {
                return Err(capture_error());
            }
            let flags = if keyframe {
                AOM_EFLAG_FORCE_KF as aom_enc_frame_flags_t
            } else {
                0
            };
            if aom_codec_encode(ctx, &image, self.index, 1, flags) != AOM_CODEC_OK {
                return Err(capture_error());
            }
            self.index += 1;
            let mut iter = ptr::null();
            let mut bytes = Vec::new();
            while let Some(pkt) = aom_codec_get_cx_data(ctx, &mut iter).as_ref() {
                if pkt.kind != AOM_CODEC_CX_FRAME_PKT {
                    continue;
                }
                let frame = pkt.data.frame;
                if frame.buf.is_null() || frame.sz > MAX_PICTURE - bytes.len() {
                    return Err(capture_error());
                }
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    frame.buf.cast::<u8>(),
                    frame.sz,
                ));
            }
            if bytes.is_empty() {
                return Err(capture_error());
            }
            Ok(bytes)
        }
    }
}

pub(super) struct Decoder {
    context: Context,
    config: Box<aom_codec_dec_cfg_t>,
    sink: Sink,
    spare: Option<Vec<u8>>,
}
impl Decoder {
    pub fn new(format: Format, sink: Sink) -> Result<Self> {
        let config = Box::new(aom_codec_dec_cfg_t {
            threads: threads(),
            w: format.width,
            h: format.height,
            allow_lowbitdepth: 1,
        });
        // SAFETY: the context is initialized before constructing its guard.
        unsafe {
            let mut raw = Box::new(mem::zeroed());
            if aom_codec_dec_init_ver(
                &mut *raw,
                aom_codec_av1_dx(),
                &*config,
                0,
                AOM_DECODER_ABI_VERSION as i32,
            ) != AOM_CODEC_OK
            {
                return Err(decode_error());
            }
            Ok(Self {
                context: Context(raw),
                config,
                sink,
                spare: None,
            })
        }
    }
    pub fn submit(&mut self, data: &[u8]) -> Result<()> {
        let (width, height) = (self.config.w, self.config.h);
        if netgo_domain::media::av1::inspect(data, width, height).is_none() {
            return Err(decode_error());
        }
        // SAFETY: libaom owns each decoded plane through the next decode.
        // Convert the visible rows to owned BGRA before advancing the decoder.
        unsafe {
            let ctx = &mut *self.context.0;
            if aom_codec_decode(ctx, data.as_ptr(), data.len(), ptr::null_mut()) != AOM_CODEC_OK {
                return Err(decode_error());
            }
            let mut iter = ptr::null();
            let image = aom_codec_get_frame(ctx, &mut iter)
                .as_ref()
                .ok_or_else(decode_error)?;
            if (image.d_w, image.d_h) != (width, height)
                || image.fmt != AOM_IMG_FMT_I420
                || image.bit_depth != 8
            {
                return Err(decode_error());
            }
            let plane = |i: usize, w: u32, h: u32| -> Result<&[u8]> {
                let stride = u32::try_from(image.stride[i]).map_err(|_| decode_error())?;
                if image.planes[i].is_null() || stride < w || stride > 32768 {
                    return Err(decode_error());
                }
                let len = (stride * (h - 1) + w) as usize;
                Ok(std::slice::from_raw_parts(image.planes[i], len))
            };
            let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
            let planar = YuvPlanarImage {
                y_plane: plane(0, width, height)?,
                y_stride: image.stride[0] as u32,
                u_plane: plane(1, cw, ch)?,
                u_stride: image.stride[1] as u32,
                v_plane: plane(2, cw, ch)?,
                v_stride: image.stride[2] as u32,
                width,
                height,
            };
            let mut bytes = self
                .spare
                .take()
                .unwrap_or_else(|| vec![0; (width * height * 4) as usize]);
            yuv::yuv420_to_bgra(
                &planar,
                &mut bytes,
                width * 4,
                YuvRange::Limited,
                YuvStandardMatrix::Bt709,
            )
            .map_err(|_| decode_error())?;
            self.spare = (self.sink)(Frame {
                width,
                height,
                bytes,
            });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn moving_marker_av1_and_decoder_restart() -> Result<()> {
        let format = Format::capture(640, 360, 2)?.with_codec(Codec::Av1);
        let mut encoder = Encoder::new(format)?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let positions = seen.clone();
        let sink: Sink = Arc::new(move |frame| {
            let scan = &frame.bytes[640 * 4 * 100..640 * 4 * 101];
            let marks: Vec<_> = scan
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, p)| p[1] > 180)
                .map(|(x, _)| x)
                .collect();
            assert!(
                (29..=35).contains(&marks.len()),
                "missing or duplicated marker: {marks:?}"
            );
            positions.lock().unwrap().push(marks[0]);
            Some(frame.bytes)
        });
        let mut decoder = Decoder::new(format, sink.clone())?;
        let mut image = vec![128; 640 * 360 * 3 / 2];
        assert!(encoder.encode(&mut image[1..], true).is_err());
        for i in 0..32 {
            image[..640 * 360].fill(48);
            for y in 84..116 {
                let x = y * 640 + i * 16;
                image[x..x + 32].fill(235);
            }
            let data = encoder.encode(&mut image, i % 16 == 0)?;
            let mut av1c = Vec::new();
            let sample = netgo_domain::media::av1::sample(&data, 640, 360, &mut av1c)
                .expect("valid AV1 Main 8-bit OBU");
            assert!(!sample.is_empty() && sample[0] >> 3 != 2);
            if i % 16 == 0 {
                assert!(Codec::Av1.random_access(&data));
                assert_eq!(av1c[0], 0x81);
                assert_eq!(av1c[2] & 0x7c, 0x0c);
                assert!(netgo_domain::media::av1::sample(&data, 320, 180, &mut av1c).is_none());
                if i > 0 {
                    decoder = Decoder::new(format, sink.clone())?;
                }
            }
            decoder.submit(&data)?;
        }
        let marks = seen.lock().unwrap();
        assert_eq!(marks.len(), 32);
        assert!(
            marks
                .iter()
                .enumerate()
                .all(|(i, x)| x.abs_diff(i * 16) <= 2),
            "{marks:?}"
        );
        Ok(())
    }
}
