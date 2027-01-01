//! Media Foundation transforms. Prefer a D3D11-aware asynchronous encoder.
//! The synchronous fallback accepts owned NV12 samples on software-only hosts.
use super::*;
use netgo_domain::media::MAX_PICTURE;
use std::{mem::ManuallyDrop, ptr};
use windows::{
    Win32::System::{Com::CoTaskMemFree, Variant::VARIANT},
    core::GUID,
};
use yuv::{YuvBiPlanarImage, YuvConversionMode, YuvRange, YuvStandardMatrix};

fn media_type(format: Format, subtype: GUID) -> WinResult<IMFMediaType> {
    let (width, height, fps) = format.dimensions();
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        ty.SetUINT64(
            &MF_MT_FRAME_SIZE,
            (u64::from(width) << 32) | u64::from(height),
        )?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(fps) << 32) | 1)?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        if subtype == MFVideoFormat_NV12 {
            ty.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;
            ty.SetUINT32(&MF_MT_SAMPLE_SIZE, width * height * 3 / 2)?;
            ty.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
        } else if format.bitrate != 0 {
            ty.SetUINT32(&MF_MT_AVG_BITRATE, format.bitrate)?;
            ty.SetUINT32(&MF_MT_MPEG2_PROFILE, 66)?;
        }
        Ok(ty)
    }
}

fn discover(encoding: bool, gpu: bool) -> WinResult<Vec<IMFActivate>> {
    let raw = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let h264 = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let (category, input, output) = if encoding {
        (MFT_CATEGORY_VIDEO_ENCODER, raw, h264)
    } else {
        (MFT_CATEGORY_VIDEO_DECODER, h264, raw)
    };
    let flags = if gpu {
        MFT_ENUM_FLAG_HARDWARE
    } else {
        MFT_ENUM_FLAG_SYNCMFT
    };
    let mut items = ptr::null_mut();
    let mut count = 0;
    unsafe {
        MFTEnumEx(
            category,
            flags | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut items,
            &mut count,
        )?;
        let mut list = Vec::new();
        if !items.is_null() {
            for item in std::slice::from_raw_parts_mut(items, count as usize) {
                list.extend(item.take());
            }
            CoTaskMemFree(Some(items.cast()));
        }
        Ok(list)
    }
}

pub(super) fn sample(data: &[u8], time: i64, fps: u32) -> WinResult<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut ptr = ptr::null_mut();
        buffer.Lock(&mut ptr, None, None)?;
        ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(10_000_000 / i64::from(fps))?;
        Ok(sample)
    }
}

fn read<R>(sample: &IMFSample, f: impl FnOnce(&[u8]) -> WinResult<R>) -> WinResult<R> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut bytes, mut size) = (ptr::null_mut(), 0);
        buffer.Lock(&mut bytes, None, Some(&mut size))?;
        let result = if size == 0 || bytes.is_null() {
            Err(E_FAIL.into())
        } else {
            f(std::slice::from_raw_parts(bytes, size as usize))
        };
        buffer.Unlock()?;
        result
    }
}

struct Transform {
    source: IMFActivate,
    transform: IMFTransform,
    format: Format,
    raw: IMFMediaType,
    output_buffer: Option<IMFSample>,
}
impl Transform {
    fn new(
        format: Format,
        encoding: bool,
        manager: Option<&IMFDXGIDeviceManager>,
    ) -> WinResult<Self> {
        Self::select(format, encoding, manager, manager.is_some())
    }
    fn select(
        format: Format,
        encoding: bool,
        manager: Option<&IMFDXGIDeviceManager>,
        hardware: bool,
    ) -> WinResult<Self> {
        let raw = media_type(format, MFVideoFormat_NV12)?;
        let compressed = media_type(format, MFVideoFormat_H264)?;
        for source in discover(encoding, hardware)? {
            let Ok(transform) = (unsafe { source.ActivateObject::<IMFTransform>() }) else {
                continue;
            };
            let codec = Self {
                source,
                transform,
                format,
                raw: raw.clone(),
                output_buffer: None,
            };
            if codec.configure(&compressed, encoding, manager).is_ok() {
                return Ok(codec);
            }
        }
        Err(E_FAIL.into())
    }
    fn configure(
        &self,
        compressed: &IMFMediaType,
        encoding: bool,
        manager: Option<&IMFDXGIDeviceManager>,
    ) -> WinResult<()> {
        let mft = &self.transform;
        unsafe {
            if let Some(manager) = manager {
                let attrs = mft.GetAttributes()?;
                if attrs.GetUINT32(&MF_SA_D3D11_AWARE)? == 0 {
                    return Err(E_FAIL.into());
                }
                attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            if let Ok(attrs) = mft.GetAttributes() {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                }
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            if let Ok(control) = mft.cast::<ICodecAPI>() {
                let _ = control.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            }
            if encoding {
                mft.SetOutputType(0, compressed, 0)?;
                mft.SetInputType(0, &self.raw, 0)?;
            } else {
                mft.SetInputType(0, compressed, 0)?;
                mft.SetOutputType(0, &self.raw, 0)?;
            }
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }
    }

    fn pull(&mut self) -> WinResult<Option<IMFSample>> {
        unsafe {
            let info = self.transform.GetOutputStreamInfo(0)?;
            if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                if self.output_buffer.is_none() {
                    let size = info.cbSize.max(if self.format.bitrate == 0 {
                        self.format.width.next_multiple_of(16)
                            * self.format.height.next_multiple_of(16)
                            * 3
                            / 2
                    } else {
                        MAX_PICTURE as u32
                    });
                    if size > 32 * 1024 * 1024 {
                        return Err(E_FAIL.into());
                    }
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
                    self.output_buffer = Some(sample);
                }
                if let Some(sample) = &self.output_buffer {
                    sample.GetBufferByIndex(0)?.SetCurrentLength(0)?;
                }
            }
            let mut out = MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(self.output_buffer.clone()),
                ..Default::default()
            };
            let result = self
                .transform
                .ProcessOutput(0, std::slice::from_mut(&mut out), &mut 0);
            // These fields are COM output parameters even on failure.
            let output = ManuallyDrop::take(&mut out.pSample);
            ManuallyDrop::drop(&mut out.pEvents);
            match result {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
                Err(e) => Err(e),
                Ok(()) => output.map(Some).ok_or_else(|| E_FAIL.into()),
            }
        }
    }
}

impl Drop for Transform {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.source.ShutdownObject();
        }
    }
}

pub(super) struct Decoder {
    codec: Transform,
    sink: Sink,
    spare: Option<Vec<u8>>,
    stride: u32,
    rows: u32,
    events: Option<IMFMediaEventGenerator>,
    need: u32,
    ready: u32,
    hardware: bool,
    needs_keyframe: bool,
}

impl Decoder {
    pub fn new(format: Format, sink: Sink) -> WinResult<Self> {
        Self::create(format, sink.clone(), true).or_else(|_| Self::create(format, sink, false))
    }
    fn create(format: Format, sink: Sink, hardware: bool) -> WinResult<Self> {
        let codec = Transform::select(format, false, None, hardware)?;
        let asynchronous = unsafe {
            codec
                .transform
                .GetAttributes()
                .ok()
                .and_then(|attrs| attrs.GetUINT32(&MF_TRANSFORM_ASYNC).ok())
                .unwrap_or(0)
                != 0
        };
        let events = asynchronous.then(|| codec.transform.cast()).transpose()?;
        Ok(Self {
            codec,
            sink,
            spare: None,
            stride: format.width,
            rows: format.height,
            events,
            need: 0,
            ready: 0,
            hardware,
            needs_keyframe: false,
        })
    }
    fn reconfigure(&mut self) -> WinResult<()> {
        let format = self.codec.format;
        unsafe {
            for index in 0..32 {
                let ty = self.codec.transform.GetOutputAvailableType(0, index)?;
                if ty.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                let dims = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (width, height) = ((dims >> 32) as u32, dims as u32);
                let stride = ty.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(width);
                if !(format.width..=format.width + 15).contains(&width)
                    || !(format.height..=format.height + 15).contains(&height)
                    || !(width..=16384).contains(&stride)
                {
                    return Err(E_FAIL.into());
                }
                self.stride = stride;
                self.rows = height;
                self.codec.output_buffer = None;
                self.codec.transform.SetOutputType(0, &ty, 0)?;
                return Ok(());
            }
        }
        Err(E_FAIL.into())
    }
    fn frame(&mut self, data: &[u8]) -> WinResult<()> {
        let (width, height, _) = self.codec.format.dimensions();
        let split = (self.stride * self.rows) as usize;
        if data.len() < split + (self.stride * height.div_ceil(2)) as usize {
            return Err(E_FAIL.into());
        }
        let (y_plane, uv_plane) = data.split_at(split);
        let image = YuvBiPlanarImage {
            y_plane,
            y_stride: self.stride,
            uv_plane,
            uv_stride: self.stride,
            width,
            height,
        };
        let mut bytes = self
            .spare
            .take()
            .unwrap_or_else(|| vec![0; (width * height * 4) as usize]);
        yuv::yuv_nv12_to_bgra(
            &image,
            &mut bytes,
            width * 4,
            YuvRange::Limited,
            YuvStandardMatrix::Bt709,
            YuvConversionMode::Balanced,
        )
        .map_err(|_| E_FAIL)?;
        self.spare = (self.sink)(Frame {
            width,
            height,
            bytes,
        });
        Ok(())
    }
    /// Return true once when switching decoders invalidates reference pictures.
    pub fn submit(&mut self, data: &[u8], time: i64) -> WinResult<bool> {
        if self.needs_keyframe && !netgo_domain::media::random_access(data) {
            return Ok(false);
        }
        self.needs_keyframe = false;
        match self.decode(data, time) {
            Ok(()) => Ok(false),
            Err(_) if self.hardware => {
                let mut fallback = Self::create(self.codec.format, self.sink.clone(), false)?;
                fallback.needs_keyframe = !netgo_domain::media::random_access(data);
                if !fallback.needs_keyframe {
                    fallback.decode(data, time)?;
                }
                let request_keyframe = fallback.needs_keyframe;
                *self = fallback;
                Ok(request_keyframe)
            }
            Err(error) => Err(error),
        }
    }
    fn update(&mut self) -> WinResult<()> {
        let Some(events) = &self.events else {
            return Ok(());
        };
        for _ in 0..32 {
            unsafe {
                let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    event => event?,
                };
                event.GetStatus()?.ok()?;
                match event.GetType()? {
                    ty if ty == METransformNeedInput.0 as u32 => {
                        self.need = self.need.saturating_add(1).min(4)
                    }
                    ty if ty == METransformHaveOutput.0 as u32 => {
                        self.ready = self.ready.saturating_add(1).min(32)
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
    fn decode(&mut self, data: &[u8], time: i64) -> WinResult<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        self.update()?;
        while self.events.is_some() && self.need == 0 {
            self.drain()?;
            if std::time::Instant::now() >= deadline {
                return Err(E_FAIL.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.update()?;
        }
        let encoded = sample(data, time, self.codec.format.fps)?;
        unsafe {
            self.codec.transform.ProcessInput(0, &encoded, 0)?;
        }
        self.need = self.need.saturating_sub(1);
        if self.events.is_some() {
            loop {
                self.update()?;
                if self.ready > 0 {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err(E_FAIL.into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        self.drain()
    }
    fn drain(&mut self) -> WinResult<()> {
        for _ in 0..32 {
            if self.events.is_some() && self.ready == 0 {
                return Ok(());
            }
            match self.codec.pull() {
                Ok(Some(sample)) => {
                    self.ready = self.ready.saturating_sub(1);
                    read(&sample, |bytes| self.frame(bytes))?;
                }
                Ok(None) => {
                    self.ready = 0;
                    return Ok(());
                }
                Err(err) if err.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.reconfigure()?,
                Err(err) => return Err(err),
            }
        }
        Err(E_FAIL.into())
    }
}

pub(super) struct Encoder {
    codec: Transform,
    events: Option<IMFMediaEventGenerator>,
    need: u32,
    ready: u32,
    parameters: Vec<u8>,
}

impl Encoder {
    pub fn new(format: Format, manager: Option<&IMFDXGIDeviceManager>) -> WinResult<Self> {
        let codec = Transform::new(format, true, manager)?;
        let events = manager.map(|_| codec.transform.cast()).transpose()?;
        let mut encoder = Self {
            codec,
            events,
            need: 0,
            ready: 0,
            parameters: Vec::new(),
        };
        if manager.is_some() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while !encoder.writable() {
                encoder.update()?;
                if std::time::Instant::now() >= deadline {
                    return Err(E_FAIL.into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        Ok(encoder)
    }
    pub fn raw(&self) -> &IMFMediaType {
        &self.codec.raw
    }
    pub fn writable(&self) -> bool {
        self.events.is_none() || self.need != 0
    }
    fn update(&mut self) -> WinResult<()> {
        let Some(events) = &self.events else {
            return Ok(());
        };
        for _ in 0..32 {
            unsafe {
                let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    other => other?,
                };
                event.GetStatus()?.ok()?;
                let ty = event.GetType()?;
                if ty == METransformNeedInput.0 as u32 {
                    self.need = (self.need + 1).min(4);
                }
                if ty == METransformHaveOutput.0 as u32 {
                    self.ready = (self.ready + 1).min(32);
                }
            }
        }
        Ok(())
    }
    pub fn submit(&mut self, sample: &IMFSample, keyframe: bool) -> WinResult<()> {
        unsafe {
            if keyframe && let Ok(control) = self.codec.transform.cast::<ICodecAPI>() {
                let _ = control.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
            self.codec.transform.ProcessInput(0, sample, 0)?;
            self.need = self.need.saturating_sub(1);
            if self.events.is_none() {
                self.ready = 1;
            }
        }
        Ok(())
    }
    pub fn drain(&mut self) -> WinResult<Option<Capture>> {
        self.update()?;
        if self.ready == 0 {
            return Ok(None);
        }
        let Some(sample) = self.codec.pull()? else {
            self.ready = 0;
            return Ok(None);
        };
        if self.events.is_some() {
            self.ready -= 1;
        }
        let mut data = read(&sample, |bytes| {
            if bytes.len() > MAX_PICTURE {
                return Err(E_FAIL.into());
            }
            Ok(bytes.to_vec())
        })?;
        complete_headers(&mut data, &mut self.parameters);
        Ok(Some(Capture::Video(data)))
    }
}

// Some encoders only emit parameter sets once. Keep a complete pair from
// this encoder instance, invalidating it if a partial update arrives.
fn complete_headers(frame: &mut Vec<u8>, parameters: &mut Vec<u8>) {
    let mut start = None;
    let mut sets = 0;
    let mut after_aud = 0;
    let mut aud = false;
    for (index, header) in frame.windows(4).enumerate() {
        if header[..3] != [0, 0, 1] {
            continue;
        }
        let offset = if index != 0 && frame[index - 1] == 0 {
            index - 1
        } else {
            index
        };
        if aud {
            after_aud = offset;
            aud = false;
        }
        match header[3] & 31 {
            9 => aud = true,
            7 => {
                start = Some(offset);
                sets = 1;
                parameters.clear();
            }
            8 => {
                sets |= 2;
                parameters.clear();
            }
            kind @ 1..=5 => {
                if let Some(begin) = start
                    && sets == 3
                    && offset - begin <= 65536
                {
                    parameters.extend_from_slice(&frame[begin..offset]);
                } else if kind == 5
                    && sets == 0
                    && !parameters.is_empty()
                    && parameters.len() + frame.len() <= MAX_PICTURE
                {
                    frame.splice(after_aud..after_aud, parameters.iter().copied());
                }
                break;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netgo_domain::media::random_access;
    use std::sync::Mutex;

    #[test]
    #[ignore = "requires the Media Foundation H.264 codecs"]
    fn moving_marker_round_trip() -> WinResult<()> {
        let _runtime = Runtime::start()?;
        let format = Format::capture(640, 360, 2).unwrap();
        let mut encoder = Encoder::new(format, None)?;
        let positions = Arc::new(Mutex::new(Vec::new()));
        let seen = positions.clone();
        let mut decoder = Decoder::new(
            Format {
                bitrate: 0,
                ..format
            },
            Arc::new(move |frame| {
                assert_eq!((frame.width, frame.height), (640, 360));
                let line = &frame.bytes[640 * 4 * 100..640 * 4 * 101];
                let marks: Vec<_> = line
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
                seen.lock().unwrap().push(marks[0]);
                Some(frame.bytes)
            }),
        )?;
        let mut image = vec![128; 640 * 360 * 3 / 2];
        let mut restarts = 0;
        for i in 0..32 {
            image[..640 * 360].fill(48);
            for y in 84..116 {
                let x = y * 640 + i * 16;
                image[x..x + 32].fill(235);
            }
            let time = i as i64 * 333333;
            encoder.submit(&sample(&image, time, 30)?, i % 16 == 0)?;
            while let Some(Capture::Video(data)) = encoder.drain()? {
                restarts += usize::from(random_access(&data));
                decoder.submit(&data, time)?;
            }
        }
        let positions = positions.lock().unwrap();
        assert!(positions.len() >= 28, "decoded {} frames", positions.len());
        assert!(
            positions
                .iter()
                .enumerate()
                .all(|(i, x)| x.abs_diff(i * 16) <= 2),
            "{positions:?}"
        );
        assert!(
            restarts >= 2,
            "only {restarts} independently decodable frames"
        );
        Ok(())
    }
}
