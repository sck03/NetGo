use super::*;
use source::{Source, Update};
use std::time::{Duration, Instant};
use windows::{
    Graphics::SizeInt32,
    Win32::Graphics::{Direct3D::*, Direct3D11::*},
};
enum Backend {
    Hardware(surface::Gpu, codec::Encoder),
    Software(Box<surface::Cpu>, codec::Encoder),
    Av1(Box<surface::Cpu>, av1::Encoder, Option<Capture>),
}

struct Pipeline {
    backend: Backend,
    format: Format,
    submitted: bool,
}
impl Pipeline {
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        size: SizeInt32,
        quality: u32,
        codec: Codec,
        gpu: bool,
    ) -> WinResult<Self> {
        let size = (size.Width as u32, size.Height as u32);
        let format = Format::capture(size.0, size.1, quality)
            .map_err(|_| E_FAIL)?
            .with_codec(codec);
        let cpu = || surface::Cpu::new(device, size, format).map(Box::new);
        let backend = match codec {
            Codec::Av1 => {
                Backend::Av1(cpu()?, av1::Encoder::new(format).map_err(|_| E_FAIL)?, None)
            }
            Codec::H264
                if gpu
                    && let Ok((encoder, processor)) =
                        surface::Gpu::new(device, context, size, format) =>
            {
                Backend::Hardware(processor, encoder)
            }
            Codec::H264 => Backend::Software(cpu()?, codec::Encoder::new(format, None)?),
        };
        Ok(Self {
            backend,
            format,
            submitted: false,
        })
    }
    fn writable(&self) -> bool {
        match &self.backend {
            Backend::Hardware(_, encoder) | Backend::Software(_, encoder) => encoder.writable(),
            Backend::Av1(_, _, pending) => pending.is_none(),
        }
    }
    fn drain(&mut self) -> WinResult<Option<Capture>> {
        match &mut self.backend {
            Backend::Hardware(_, encoder) | Backend::Software(_, encoder) => encoder.drain(),
            Backend::Av1(_, _, pending) => Ok(pending.take()),
        }
    }
    fn submit(
        &mut self,
        context: &ID3D11DeviceContext,
        texture: Option<&ID3D11Texture2D>,
        time: i64,
        keyframe: bool,
    ) -> WinResult<()> {
        let keyframe = keyframe || !self.submitted;
        match &mut self.backend {
            Backend::Hardware(surface, encoder) => {
                encoder.submit(
                    &surface.process(context, texture, time, self.format.fps)?,
                    keyframe,
                )?;
            }
            Backend::Software(surface, encoder) => {
                let bytes = surface.process(context, texture)?;
                encoder.submit(&codec::sample(bytes, time, self.format.fps)?, keyframe)?;
            }
            Backend::Av1(surface, encoder, pending) => {
                let bytes = surface.process(context, texture)?;
                *pending = Some(Capture::Video(
                    encoder.encode(bytes, keyframe).map_err(|_| E_FAIL)?,
                ));
            }
        }
        self.submitted = true;
        Ok(())
    }
}

pub(super) struct Screen {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    source: Source,
    pipeline: Pipeline,
    size: SizeInt32,
    quality: u32,
    keyframe: bool,
    start: Instant,
    next: Instant,
    last_frame: Option<Instant>,
    waiting: Option<Instant>,
    opened: Instant,
}

fn device() -> WinResult<(ID3D11Device, ID3D11DeviceContext)> {
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut device, mut context) = (None, None);
        let flags = if driver == D3D_DRIVER_TYPE_HARDWARE {
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT
        } else {
            D3D11_CREATE_DEVICE_BGRA_SUPPORT
        };
        if unsafe {
            D3D11CreateDevice(
                None,
                driver,
                Default::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .is_ok()
            && let (Some(device), Some(context)) = (device, context)
        {
            return Ok((device, context));
        }
    }
    Err(E_FAIL.into())
}

impl Screen {
    pub fn new(display: Display, quality: u32, codec: Codec) -> WinResult<Self> {
        let (device, context) = device()?;
        let format = Format::capture(display.width, display.height, quality).map_err(|_| E_FAIL)?;
        let (source, size) = Source::new(&device, display, format.fps)?;
        let pipeline = Pipeline::new(&device, &context, size, quality, codec, true)?;
        let start = Instant::now();
        Ok(Self {
            device,
            context,
            source,
            pipeline,
            size,
            quality,
            keyframe: true,
            start,
            next: start,
            last_frame: None,
            waiting: None,
            opened: start,
        })
    }
    pub fn format(&self) -> Format {
        self.pipeline.format
    }
    pub fn keyframe(&mut self) {
        self.keyframe = true;
    }
    fn reset(&mut self, size: SizeInt32, gpu: bool) -> WinResult<()> {
        self.pipeline = Pipeline::new(
            &self.device,
            &self.context,
            size,
            self.quality,
            self.format().codec,
            gpu,
        )?;
        self.size = size;
        self.opened = Instant::now();
        self.waiting = None;
        self.last_frame = None;
        self.keyframe = true;
        Ok(())
    }
    fn fallback(&mut self, err: windows::core::Error) -> WinResult<()> {
        if !matches!(self.pipeline.backend, Backend::Hardware(..)) {
            return Err(err);
        }
        // Starting a new pool also obtains an initial picture on a static desktop.
        if let Source::Graphics(g) = &self.source {
            g.refresh(self.size)?;
        }
        self.reset(self.size, false)
    }
    fn output(&mut self) -> WinResult<Option<Capture>> {
        match self.pipeline.drain() {
            Ok(Some(packet)) => {
                self.waiting = None;
                Ok(Some(packet))
            }
            Ok(None)
                if self
                    .waiting
                    .is_none_or(|t| t.elapsed() < Duration::from_secs(2)) =>
            {
                Ok(None)
            }
            result => {
                self.fallback(result.err().unwrap_or_else(|| E_FAIL.into()))?;
                Ok(None)
            }
        }
    }
    pub fn poll(&mut self) -> WinResult<Option<Capture>> {
        if let Some(packet) = self.output()? {
            return Ok(Some(packet));
        }
        let now = Instant::now();
        if now < self.next || !self.pipeline.writable() {
            return Ok(None);
        }
        let update = self.source.next(&self.device, self.size)?;
        let texture = match &update {
            Some(Update::Resized(size)) => {
                self.reset(*size, true)?;
                let (w, h, fps) = self.format().dimensions();
                return Ok(Some(Capture::Format(w, h, fps, None)));
            }
            Some(Update::Texture(texture, _lease)) => Some(texture),
            // A delayed codec may need another sample to emit its first
            // frame. A static screen otherwise sends only a sparse refresh.
            None if self.pipeline.submitted
                && (self.keyframe
                    || self.waiting.is_some()
                    || self
                        .last_frame
                        .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))) =>
            {
                None
            }
            None => {
                if !self.pipeline.submitted && self.opened.elapsed() > Duration::from_secs(5) {
                    return Err(E_FAIL.into());
                }
                return Ok(None);
            }
        };
        let timestamp = self.start.elapsed().as_nanos() as i64 / 100;
        let submitted = self
            .pipeline
            .submit(&self.context, texture, timestamp, self.keyframe);
        drop(update);
        if let Err(err) = submitted {
            self.fallback(err)?;
            return Ok(None);
        }
        self.waiting.get_or_insert(now);
        self.last_frame = Some(now);
        self.keyframe = false;
        let period = Duration::from_nanos(1_000_000_000 / u64::from(self.format().fps));
        self.next = if now.duration_since(self.next) > period {
            now + period
        } else {
            self.next + period
        };
        self.output()
    }
}
