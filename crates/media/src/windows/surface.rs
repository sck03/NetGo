//! The capture texture is borrowed only while the frame is open. The GPU path
//! converts directly into pooled encoder samples. Software fallback maps a
//! reusable staging resource, respecting row pitch and the selected aspect.
use super::*;
use codec::Encoder;
use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};
use std::{mem::ManuallyDrop, ptr};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
    },
    core::BOOL,
};
use yuv::{BufferStoreMut, YuvBiPlanarImageMut, YuvConversionMode, YuvRange, YuvStandardMatrix};

pub(super) struct Gpu {
    processor: ID3D11VideoProcessor,
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    allocator: IMFVideoSampleAllocatorEx,
    _manager: IMFDXGIDeviceManager,
    latest: ID3D11Texture2D,
}

fn texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    staging: bool,
) -> WinResult<ID3D11Texture2D> {
    let mut texture = None;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: if staging {
            DXGI_FORMAT_B8G8R8A8_UNORM
        } else {
            DXGI_FORMAT_NV12
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        CPUAccessFlags: if staging {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        ..Default::default()
    };
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
    }
    texture.ok_or_else(|| E_FAIL.into())
}

impl Gpu {
    pub fn new(
        device: &ID3D11Device,
        copy: &ID3D11DeviceContext,
        size: (u32, u32),
        format: Format,
    ) -> WinResult<(Encoder, Self)> {
        let (width, height, fps) = format.dimensions();
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        unsafe {
            let threads: ID3D11Multithread = copy.cast()?;
            let _ = threads.SetMultithreadProtected(true);
            let video: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = copy.cast()?;
            let enumerator =
                video.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: rate,
                    InputWidth: size.0,
                    InputHeight: size.1,
                    OutputFrameRate: rate,
                    OutputWidth: width,
                    OutputHeight: height,
                    Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                })?;
            let processor = video.CreateVideoProcessor(&enumerator, 0)?;
            let rect = |w, h| RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            let output = rect(width, height);
            context.VideoProcessorSetStreamSourceRect(
                &processor,
                0,
                true,
                Some(&rect(size.0, size.1)),
            );
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&output));
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&output));
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or(E_FAIL)?;
            manager.ResetDevice(device, token)?;
            let encoder = Encoder::new(format, Some(&manager))?;
            let mut out = ptr::null_mut();
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut out)?;
            let allocator = IMFVideoSampleAllocatorEx::from_raw(out);
            allocator.SetDirectXManager(&manager)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.ok_or(E_FAIL)?;
            attrs.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
            attrs.SetUINT32(&MF_SA_BUFFERS_PER_SAMPLE, 1)?;
            allocator.InitializeSampleAllocatorEx(3, 8, &attrs, encoder.raw())?;
            let latest = texture(device, width, height, false)?;
            Ok((
                encoder,
                Self {
                    processor,
                    video,
                    context,
                    enumerator,
                    allocator,
                    _manager: manager,
                    latest,
                },
            ))
        }
    }

    pub fn process(
        &self,
        copy: &ID3D11DeviceContext,
        source: Option<&ID3D11Texture2D>,
        time: i64,
        fps: u32,
    ) -> WinResult<IMFSample> {
        unsafe {
            let sample = self.allocator.AllocateSample()?;
            let surface: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut out = ptr::null_mut();
            surface.GetResource(&ID3D11Texture2D::IID, &mut out)?;
            let target = ID3D11Texture2D::from_raw(out);
            let index = surface.GetSubresourceIndex()?;
            if let Some(source) = source {
                let mut input = None;
                self.video.CreateVideoProcessorInputView(
                    source,
                    &self.enumerator,
                    &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut input),
                )?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                target.GetDesc(&mut desc);
                let mut view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC::default();
                if desc.ArraySize > 1 {
                    view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2DARRAY;
                    view.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_VPOV {
                        MipSlice: index % desc.MipLevels,
                        FirstArraySlice: index / desc.MipLevels,
                        ArraySize: 1,
                    };
                } else {
                    view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
                    view.Anonymous.Texture2D = D3D11_TEX2D_VPOV { MipSlice: index };
                }
                let mut output = None;
                self.video.CreateVideoProcessorOutputView(
                    &target,
                    &self.enumerator,
                    &view,
                    Some(&mut output),
                )?;
                let output = output.ok_or(E_FAIL)?;
                let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                    Enable: BOOL(1),
                    pInputSurface: ManuallyDrop::new(input),
                    ..Default::default()
                };
                let result = self.context.VideoProcessorBlt(
                    &self.processor,
                    &output,
                    0,
                    std::slice::from_ref(&stream),
                );
                ManuallyDrop::drop(&mut stream.pInputSurface);
                result?;
                copy.CopySubresourceRegion(&self.latest, 0, 0, 0, 0, &target, index, None);
            } else {
                copy.CopySubresourceRegion(&target, index, 0, 0, 0, &self.latest, 0, None);
            }
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(10_000_000 / i64::from(fps))?;
            Ok(sample)
        }
    }
}

pub(super) struct Cpu {
    staging: ID3D11Texture2D,
    resizer: Resizer,
    resized: Image<'static>,
    pixels: Vec<u8>,
    format: Format,
    size: (u32, u32),
}
impl Cpu {
    pub fn new(device: &ID3D11Device, size: (u32, u32), format: Format) -> WinResult<Self> {
        let staging = texture(device, size.0, size.1, true)?;
        let resized = Image::new(format.width, format.height, PixelType::U8x4);
        let pixels = vec![0; (format.width * format.height * 3 / 2) as usize];
        Ok(Self {
            staging,
            resizer: Resizer::new(),
            resized,
            pixels,
            format,
            size,
        })
    }

    fn convert(&mut self, data: &[u8], stride: u32) -> WinResult<()> {
        let (width, height, _) = self.format.dimensions();
        let (bytes, row) = if self.size == (width, height) {
            (data, stride)
        } else {
            // Represent padding as extra pixels, then crop them off before filtering.
            let source = ImageRef::new(stride / 4, self.size.1, data, PixelType::U8x4)
                .map_err(|_| E_FAIL)?;
            let opts = ResizeOptions::new()
                .use_alpha(false)
                .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
                .crop(0., 0., f64::from(self.size.0), f64::from(self.size.1));
            self.resizer
                .resize(&source, &mut self.resized, Some(&opts))
                .map_err(|_| E_FAIL)?;
            (self.resized.buffer(), width * 4)
        };
        let (y, uv) = self.pixels.split_at_mut((width * height) as usize);
        let mut frame = YuvBiPlanarImageMut {
            y_plane: BufferStoreMut::Borrowed(y),
            y_stride: width,
            uv_plane: BufferStoreMut::Borrowed(uv),
            uv_stride: width,
            width,
            height,
        };
        yuv::bgra_to_yuv_nv12(
            &mut frame,
            bytes,
            row,
            YuvRange::Limited,
            YuvStandardMatrix::Bt709,
            YuvConversionMode::Balanced,
        )
        .map_err(|_| E_FAIL.into())
    }
    pub fn process(
        &mut self,
        copy: &ID3D11DeviceContext,
        source: Option<&ID3D11Texture2D>,
    ) -> WinResult<&mut [u8]> {
        if let Some(source) = source {
            unsafe {
                copy.CopyResource(&self.staging, source);
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                copy.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                let result = if !map.pData.is_null() && map.RowPitch >= self.size.0 * 4 {
                    let length = map.RowPitch as usize * self.size.1 as usize;
                    self.convert(
                        std::slice::from_raw_parts(map.pData.cast(), length),
                        map.RowPitch,
                    )
                } else {
                    Err(E_FAIL.into())
                };
                copy.Unmap(&self.staging, 0);
                result?;
            }
        }
        Ok(&mut self.pixels)
    }
}
