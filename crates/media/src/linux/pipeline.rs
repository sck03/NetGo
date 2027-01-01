//! Native GStreamer ownership. Never drop compressed reference pictures.
//! Leaky queues are limited to raw video before encoding and stale PCM.
use super::*;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app::{AppSink, AppSrc};
use gstreamer_video as video;
use netgo_domain::media::{MAX_PCM, MAX_PICTURE};
use std::time::{Duration, Instant};
use video::prelude::*;

fn pipeline_error<T>(_: T) -> Error {
    capture_error()
}

struct Pipeline(gst::Pipeline);
impl Pipeline {
    fn new(description: &str) -> Result<Self> {
        let pipeline = gst::parse::launch(description)
            .map_err(pipeline_error)?
            .downcast::<gst::Pipeline>()
            .map_err(pipeline_error)?;
        Ok(Self(pipeline))
    }
    fn source(&self) -> Result<AppSrc> {
        self.0
            .by_name("input")
            .and_then(|s| s.downcast().ok())
            .ok_or_else(decode_error)
    }
    fn sink(&self) -> Result<AppSink> {
        self.0
            .by_name("output")
            .and_then(|s| s.downcast().ok())
            .ok_or_else(capture_error)
    }
    fn start(&self) -> Result<()> {
        self.0
            .set_state(gst::State::Playing)
            .map_err(pipeline_error)?;
        Ok(())
    }
    fn healthy(&self) -> bool {
        let Some(bus) = self.0.bus() else {
            return false;
        };
        while let Some(msg) = bus.pop() {
            if matches!(
                msg.view(),
                gst::MessageView::Error(_) | gst::MessageView::Eos(_)
            ) {
                #[cfg(test)]
                eprintln!("media pipeline: {msg:?}");
                return false;
            }
        }
        true
    }
}
impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

const AV1: &str = "video/x-av1,stream-format=obu-stream,alignment=tu";
const AVC: &str = "video/x-h264,stream-format=byte-stream,alignment=au";

pub fn supports_av1() -> bool {
    gst::init().is_ok()
        && gst::ElementFactory::find("av1parse").is_some()
        && ["dav1ddec", "av1dec", "avdec_av1", "vaav1dec", "nvav1dec"]
            .iter()
            .any(|name| gst::ElementFactory::find(name).is_some())
}

pub(super) struct Encoder {
    pipeline: Pipeline,
    output: AppSink,
    first: Option<Vec<u8>>,
}
impl Encoder {
    pub fn new(mut source: impl FnMut() -> Result<String>, format: Format) -> Result<Self> {
        let (width, height, fps) = format.dimensions();
        let size = format!("width={width},height={height},pixel-aspect-ratio=1/1");
        let rate = format.bitrate / 1000;
        let sw = "videoconvertscale n-threads=2 add-borders=false ! video/x-raw";
        let (choices, parser, caps) = match format.codec {
            Codec::Av1 => (
                vec![
                    (
                        "vaav1enc",
                        format!(
                            "vapostproc ! video/x-raw(memory:VAMemory),format=NV12,{size} ! vaav1enc bitrate={rate} key-int-max={fps}"
                        ),
                    ),
                    (
                        "nvav1enc",
                        format!(
                            "{sw},format=NV12,{size} ! nvav1enc bitrate={rate} gop-size={fps} zerolatency=true"
                        ),
                    ),
                    (
                        "av1enc",
                        format!(
                            "{sw},format=I420,{size} ! av1enc usage-profile=realtime cpu-used=10 lag-in-frames=0 row-mt=true threads=4 target-bitrate={rate} end-usage=cbr keyframe-max-dist={fps}"
                        ),
                    ),
                ],
                "av1parse",
                AV1,
            ),
            Codec::H264 => (
                vec![
                    (
                        "vah264enc",
                        format!(
                            "vapostproc ! video/x-raw(memory:VAMemory),format=NV12,{size} ! vah264enc bitrate={rate} key-int-max={fps} b-frames=0"
                        ),
                    ),
                    (
                        "nvh264enc",
                        format!(
                            "{sw},format=NV12,{size} ! nvh264enc bitrate={rate} gop-size={fps} zerolatency=true"
                        ),
                    ),
                    (
                        "x264enc",
                        format!(
                            "{sw},format=I420,{size} ! x264enc tune=zerolatency speed-preset=ultrafast bitrate={rate} key-int-max={fps} threads=2"
                        ),
                    ),
                    (
                        "openh264enc",
                        format!(
                            "{sw},format=I420,{size} ! openh264enc bitrate={} gop-size={fps} complexity=low",
                            format.bitrate
                        ),
                    ),
                ],
                "video/x-h264,profile=constrained-baseline ! h264parse config-interval=-1",
                AVC,
            ),
        };
        for (factory, encoder) in choices {
            if gst::ElementFactory::find(factory).is_none() {
                continue;
            }
            let source = source()?;
            let desc = format!(
                "{source} ! videorate drop-only=true ! video/x-raw,framerate={fps}/1 \
                ! queue max-size-buffers=2 max-size-bytes=0 max-size-time=0 leaky=downstream \
                ! {encoder} ! {parser} ! {caps} \
                ! appsink name=output sync=false max-buffers=2 enable-last-sample=false"
            );
            if let Ok(encoder) = Self::try_open(&desc, format.codec) {
                return Ok(encoder);
            }
        }
        Err(capture_error())
    }
    fn try_open(desc: &str, codec: Codec) -> Result<Self> {
        let pipeline = Pipeline::new(desc)?;
        let output = pipeline.sink()?;
        pipeline.start()?;
        let mut encoder = Self {
            pipeline,
            output,
            first: None,
        };
        // Discovering an element does not prove its GPU or driver is usable.
        let until = Instant::now() + Duration::from_millis(900);
        while Instant::now() < until {
            if let Some(data) = encoder.read(gst::ClockTime::from_mseconds(25))?
                && codec.random_access(&data)
            {
                encoder.first = Some(data);
                return Ok(encoder);
            }
        }
        Err(capture_error())
    }
    fn read(&self, timeout: gst::ClockTime) -> Result<Option<Vec<u8>>> {
        if !self.pipeline.healthy() {
            return Err(capture_error());
        }
        let Some(sample) = self.output.try_pull_sample(timeout) else {
            return Ok(None);
        };
        let buffer = sample.buffer().ok_or_else(capture_error)?;
        if !(1..=MAX_PICTURE).contains(&buffer.size()) {
            return Err(capture_error());
        }
        let bytes = buffer.map_readable().map_err(pipeline_error)?;
        Ok(Some(bytes.as_slice().to_vec()))
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        let data = match self.first.take() {
            Some(data) => Some(data),
            None => self.read(gst::ClockTime::ZERO)?,
        };
        Ok(data.map(Capture::Video))
    }
    pub fn keyframe(&self) {
        let event = video::UpstreamForceKeyUnitEvent::builder()
            .all_headers(true)
            .build();
        let _ = self.output.send_event(event);
    }
}

fn frame(sample: &gst::Sample, format: Format) -> Option<Frame> {
    let info = video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let (width, height, _) = format.dimensions();
    if info.width() != width || info.height() != height || info.format() != video::VideoFormat::Bgra
    {
        return None;
    }
    let raw = video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let stride = usize::try_from(raw.plane_stride()[0]).ok()?;
    let row = width as usize * 4;
    let data = raw.plane_data(0).ok()?;
    if stride < row || data.len() < stride.checked_mul(height as usize)? {
        return None;
    }
    let bytes = if stride == row {
        data[..row * height as usize].to_vec()
    } else {
        let mut bytes = Vec::with_capacity(row * height as usize);
        for line in data.chunks_exact(stride).take(height as usize) {
            bytes.extend_from_slice(&line[..row]);
        }
        bytes
    };
    Some(Frame {
        width,
        height,
        bytes,
    })
}

pub(crate) struct Viewer {
    pipeline: Pipeline,
    video: AppSrc,
    duration: gst::ClockTime,
}
impl Viewer {
    pub fn new(format: Format, sink: Sink) -> Result<Self> {
        gst::init().map_err(|_| decode_error())?;
        let (width, height, fps) = format.dimensions();
        let (caps, parser) = match format.codec {
            Codec::H264 => (AVC, "h264parse"),
            Codec::Av1 if supports_av1() => (AV1, "av1parse"),
            Codec::Av1 => return Err(decode_error()),
        };
        let description = format!(
            "appsrc name=input is-live=true format=time max-buffers=3 max-bytes=0 \
            caps={caps},width={width},height={height},framerate={fps}/1 \
            ! {parser} ! decodebin ! videoconvert ! video/x-raw,format=BGRA,width={width},height={height} \
            ! appsink name=output sync=false enable-last-sample=false max-buffers=1"
        );
        let pipeline = Pipeline::new(&description).map_err(|_| decode_error())?;
        let video = pipeline.source()?;
        let output = pipeline.sink().map_err(|_| decode_error())?;
        output.set_callbacks(
            gstreamer_app::AppSinkCallbacks::builder()
                .new_sample(move |output| {
                    let sample = output.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    drop(sink(frame(&sample, format).ok_or(gst::FlowError::Error)?));
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        pipeline.start().map_err(|_| decode_error())?;
        Ok(Self {
            pipeline,
            video,
            duration: gst::ClockTime::SECOND / u64::from(fps),
        })
    }
    pub fn video(&mut self, bytes: Vec<u8>, time: i64) -> Result<()> {
        let start = Instant::now();
        while self.video.current_level_buffers() >= 3 {
            if start.elapsed() >= Duration::from_secs(2) || !self.pipeline.healthy() {
                return Err(decode_error());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if !self.pipeline.healthy() {
            return Err(decode_error());
        }
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        let writable = buffer.get_mut().ok_or_else(decode_error)?;
        writable.set_pts(gst::ClockTime::from_nseconds(
            (time.max(0) as u64).saturating_mul(100).min(u64::MAX - 1),
        ));
        writable.set_duration(self.duration);
        self.video.push_buffer(buffer).map_err(|_| decode_error())?;
        Ok(())
    }
}

pub(crate) struct AudioPlayer {
    pipeline: Pipeline,
    source: AppSrc,
}
impl AudioPlayer {
    pub fn new() -> Result<Self> {
        gst::init().map_err(|_| decode_error())?;
        let pipeline = Pipeline::new(
            "appsrc name=input is-live=true format=time do-timestamp=true max-buffers=4 max-bytes=0 leaky-type=downstream \
            caps=audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
            ! audioconvert ! audioresample ! autoaudiosink sync=false",
        )?;
        let source = pipeline.source()?;
        pipeline.start()?;
        Ok(Self { pipeline, source })
    }
    pub fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        if !self.pipeline.healthy() {
            return Err(decode_error());
        }
        self.source
            .push_buffer(gst::Buffer::from_mut_slice(bytes))
            .map_err(|_| decode_error())?;
        Ok(())
    }
}

pub(super) struct Recorder {
    pipeline: Pipeline,
    source: gst::Element,
    output: AppSink,
    remaining: Vec<u8>,
    offset: usize,
}
impl Recorder {
    pub fn new() -> Result<Self> {
        let pipeline = Pipeline::new(
            "pulsesrc name=monitor device=@DEFAULT_MONITOR@ client-name=NetGo buffer-time=60000 latency-time=20000 \
            ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
            ! appsink name=output sync=false max-buffers=3 drop=true enable-last-sample=false",
        )?;
        let output = pipeline.sink()?;
        let source = pipeline.0.by_name("monitor").ok_or_else(capture_error)?;
        pipeline
            .0
            .set_state(gst::State::Paused)
            .map_err(pipeline_error)?;
        pipeline
            .0
            .state(gst::ClockTime::from_mseconds(400))
            .0
            .map_err(pipeline_error)?;
        Ok(Self {
            pipeline,
            source,
            output,
            remaining: Vec::new(),
            offset: 0,
        })
    }
    pub fn start(&self) -> Result<()> {
        self.pipeline.start()
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        if !self.pipeline.healthy() {
            return Err(capture_error());
        }
        if self.offset == self.remaining.len() {
            self.remaining.clear();
            self.offset = 0;
            let Some(sample) = self.output.try_pull_sample(gst::ClockTime::ZERO) else {
                return Ok(None);
            };
            let device = self.source.property::<Option<String>>("current-device");
            if !device.as_deref().is_some_and(|d| d.ends_with(".monitor")) {
                return Err(capture_error());
            }
            let buffer = sample.buffer().ok_or_else(capture_error)?;
            if buffer.size() > MAX_PCM * 8 || !buffer.size().is_multiple_of(4) {
                return Err(capture_error());
            }
            self.remaining
                .extend_from_slice(buffer.map_readable().map_err(pipeline_error)?.as_slice());
        }
        let end = (self.offset + MAX_PCM).min(self.remaining.len());
        let bytes = self.remaining[self.offset..end].to_vec();
        self.offset = end;
        Ok(Some(Capture::Audio(bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the GStreamer H.264 and AV1 plugins"]
    fn synthetic_stream_and_refresh() {
        gst::init().unwrap();
        for codec in [Codec::H264, Codec::Av1] {
            round_trip(codec);
        }
    }
    fn round_trip(codec: Codec) {
        let format = Format::capture(640, 360, 2).unwrap().with_codec(codec);
        let setup = Instant::now();
        let mut encoder = Encoder::new(
            || Ok("videotestsrc is-live=true pattern=ball".into()),
            format,
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut viewer = Viewer::new(
            format,
            Arc::new(move |frame| {
                let _ = tx.send(frame);
                None
            }),
        )
        .unwrap();
        let mut payload = 0;
        let start = Instant::now();
        let (mut packets, mut starts, mut decoded) = (0, 0, 0);
        // Older av1enc releases ignore force-key-unit events. The configured
        // one-second GOP still bounds recovery; wait for that keyframe too.
        while (decoded < 12 || starts < 2) && start.elapsed() < Duration::from_secs(5) {
            if let Some(Capture::Video(bytes)) = encoder.poll().unwrap() {
                starts += usize::from(codec.random_access(&bytes));
                if codec == Codec::Av1 {
                    let mut config = Vec::new();
                    assert!(
                        netgo_domain::media::av1::sample(&bytes, 640, 360, &mut config).is_some()
                    );
                    if codec.random_access(&bytes) {
                        assert_eq!(config[0], 0x81);
                    }
                }
                payload += bytes.len();
                viewer.video(bytes, packets * 333333).unwrap();
                packets += 1;
                if packets == 4 {
                    encoder.keyframe();
                }
            }
            if let Ok(frame) = rx.try_recv() {
                assert_eq!(frame.bytes.len(), 640 * 360 * 4);
                assert!(
                    frame
                        .bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[1] > 160 && p[3] == 255)
                );
                decoded += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!(
            "{codec:?}: setup {:?}, {decoded} frames in {:?}, {starts} keyframes, {payload} bytes",
            start - setup,
            start.elapsed()
        );
        assert!(decoded >= 12);
        assert!(starts >= 2);
    }
}
