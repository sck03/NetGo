//! Keep only the latest complete source surface, before inter-frame encoding.
//! Idle notifications never replace the last image or clear the cursor area.
use super::*;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{CVImageBuffer, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::*;
use std::{
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

// SAFETY: both objects below are immutable and retained during transfer.
// A surface has a single reader. Its base address is accessed only under
// the read lock in buffers.rs. No SCStream or UI object changes threads.
struct Surface(CFRetained<CVImageBuffer>);
unsafe impl Send for Surface {}
struct Selection(Retained<SCDisplay>);
unsafe impl Send for Selection {}

struct State {
    latest: Mutex<Option<Surface>>,
    stopped: AtomicBool,
    recorder: Mutex<audio::Recorder>,
}

fn status(sample: &CMSampleBuffer) -> Option<SCFrameStatus> {
    // SAFETY: ScreenCaptureKit documents the first attachment as a dictionary
    // with an NSNumber under SCStreamFrameInfoStatus. All values are borrowed.
    unsafe {
        let attachments = sample.sample_attachments_array(false)?;
        if attachments.count() == 0 {
            return None;
        }
        let info = attachments
            .value_at_index(0)
            .cast::<CFDictionary>()
            .as_ref()?;
        let key = ptr::from_ref(SCStreamFrameInfoStatus).cast();
        let number = info.value(key).cast::<CFNumber>().as_ref()?;
        Some(SCFrameStatus(number.as_isize()?))
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "NetGoStreamReceiver"]
    #[ivars = State]
    struct ReceiverObject;

    unsafe impl NSObjectProtocol for ReceiverObject {}
    unsafe impl SCStreamDelegate for ReceiverObject {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, _error: &NSError) {
            self.ivars().stopped.store(true, Ordering::Release);
        }
    }
    unsafe impl SCStreamOutput for ReceiverObject {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            let state = self.ivars();
            if !unsafe { sample.is_valid() && sample.data_is_ready() } {
                return;
            }
            if kind == SCStreamOutputType::Screen {
                match status(sample) {
                    Some(SCFrameStatus::Complete) => {
                        if let Some(image) = unsafe { sample.image_buffer() }
                            && let Ok(mut slot) = state.latest.lock()
                        {
                            *slot = Some(Surface(image));
                        }
                    }
                    Some(
                        SCFrameStatus::Stopped | SCFrameStatus::Suspended | SCFrameStatus::Blank,
                    ) => {
                        state.stopped.store(true, Ordering::Release);
                    }
                    _ => {}
                }
            } else if kind == SCStreamOutputType::Audio
                && let Ok(mut recorder) = state.recorder.lock()
            {
                recorder.record(sample);
            }
        }
    }
);

fn display(id: u32, until: Instant) -> Result<Selection> {
    let (tx, rx) = mpsc::sync_channel(1);
    let handler = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
        // SAFETY: content and its display array live through this completion.
        let selection = unsafe {
            content
                .as_ref()
                .and_then(|content| content.displays().iter().find(|d| d.displayID() == id))
        };
        let _ = tx.try_send(selection.map(Selection));
    });
    unsafe {
        SCShareableContent::getShareableContentWithCompletionHandler(&handler);
    }
    rx.recv_timeout(until.saturating_duration_since(Instant::now()))
        .ok()
        .flatten()
        .ok_or_else(capture_error)
}

enum Encoder {
    H264(h264::Encoder),
    Av1(av1::Encoder, Vec<u8>),
}

pub(super) struct Screen {
    stream: Retained<SCStream>,
    receiver: Retained<ReceiverObject>,
    sound: Receiver<Vec<u8>>,
    encoder: Encoder,
    format: Format,
    last: Option<Surface>,
    last_at: Instant,
    waiting: Option<Instant>,
    force: bool,
    prefer_audio: bool,
}

impl Screen {
    pub fn new(id: u32, format: Format, sound: bool) -> Result<Self> {
        autoreleasepool(|_| Self::start(id, format, sound))
    }
    fn start(id: u32, format: Format, audio: bool) -> Result<Self> {
        let until = Instant::now() + Duration::from_secs(4);
        let encoder = match format.codec {
            Codec::H264 => Encoder::H264(h264::Encoder::new(format)?),
            Codec::Av1 => Encoder::Av1(
                av1::Encoder::new(format)?,
                vec![0; (format.width * format.height * 3 / 2) as usize],
            ),
        };
        let selection = display(id, until)?;
        let (tx, sound) = mpsc::sync_channel(3);
        let receiver = ReceiverObject::alloc().set_ivars(State {
            latest: Mutex::default(),
            stopped: AtomicBool::new(false),
            recorder: Mutex::new(audio::Recorder::new(tx)),
        });
        // SAFETY: initialize ivars before NSObject.init. SCStream retains its
        // output and dispatch queue. Completions touch only owned channels.
        unsafe {
            let receiver: Retained<ReceiverObject> = msg_send![super(receiver), init];
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &selection.0,
                &NSArray::new(),
            );
            let config = SCStreamConfiguration::new();
            config.setWidth(format.width as usize);
            config.setHeight(format.height as usize);
            config.setMinimumFrameInterval(CMTime::new(1, format.fps as i32));
            config.setQueueDepth(4);
            config.setShowsCursor(true);
            config.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            if audio {
                config.setCapturesAudio(true);
                config.setExcludesCurrentProcessAudio(true);
                config.setSampleRate(48000);
                config.setChannelCount(2);
            }
            let delegate = ProtocolObject::from_ref(&*receiver);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(delegate),
            );
            let queue = DispatchQueue::new("org.netgo.display", None);
            let output = ProtocolObject::from_ref(&*receiver);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    output,
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|_| capture_error())?;
            if audio {
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(
                        output,
                        SCStreamOutputType::Audio,
                        Some(&queue),
                    )
                    .map_err(|_| capture_error())?;
            }
            let (tx, started) = mpsc::sync_channel(1);
            let handler = RcBlock::new(move |error: *mut NSError| {
                let _ = tx.try_send(error.is_null());
            });
            stream.startCaptureWithCompletionHandler(Some(&handler));
            if started.recv_timeout(until.saturating_duration_since(Instant::now())) != Ok(true) {
                stream.stopCaptureWithCompletionHandler(None);
                return Err(capture_error());
            }
            Ok(Self {
                stream,
                receiver,
                sound,
                encoder,
                format,
                last: None,
                last_at: Instant::now(),
                waiting: None,
                force: true,
                prefer_audio: false,
            })
        }
    }
    pub fn keyframe(&mut self) {
        self.force = true;
    }
    pub fn poll(&mut self) -> Result<Option<Capture>> {
        if self.receiver.ivars().stopped.load(Ordering::Acquire) {
            return Err(capture_error());
        }
        if self.prefer_audio
            && let Ok(data) = self.sound.try_recv()
        {
            self.prefer_audio = false;
            return Ok(Some(Capture::Audio(data)));
        }
        if let Some(frame) = self.video()? {
            self.prefer_audio = true;
            return Ok(Some(frame));
        }
        Ok(self.sound.try_recv().ok().map(Capture::Audio))
    }
    fn video(&mut self) -> Result<Option<Capture>> {
        if let Encoder::H264(encoder) = &mut self.encoder {
            if let Some(frame) = encoder.drain()? {
                self.waiting = None;
                return Ok(Some(frame));
            }
            if self
                .waiting
                .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
            {
                return Err(capture_error());
            }
            if !encoder.writable() {
                return Ok(None);
            }
        }
        let next = self
            .receiver
            .ivars()
            .latest
            .lock()
            .map_err(|_| capture_error())?
            .take();
        if next.is_some() {
            self.last = next;
        } else if !self.force
            && self.last_at.elapsed() < Duration::from_secs(2)
            && !(self.waiting.is_some() && self.last_at.elapsed() > Duration::from_millis(80))
        {
            return Ok(None);
        }
        let Some(Surface(image)) = &self.last else {
            if self.last_at.elapsed() > Duration::from_secs(4) {
                return Err(capture_error());
            }
            return Ok(None);
        };
        self.last_at = Instant::now();
        let keyframe = std::mem::take(&mut self.force);
        match &mut self.encoder {
            Encoder::H264(encoder) => {
                encoder.submit(image, keyframe)?;
                self.waiting.get_or_insert(self.last_at);
                Ok(None)
            }
            Encoder::Av1(encoder, pixels) => {
                buffers::nv12(image, self.format, pixels)?;
                Ok(Some(Capture::Video(encoder.encode(pixels, keyframe)?)))
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        autoreleasepool(|_| unsafe {
            self.stream.stopCaptureWithCompletionHandler(None);
        });
    }
}
