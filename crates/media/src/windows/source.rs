//! Monitor capture. A WinRT frame stays open until the GPU copy is queued.
//! Only systems without the monitor interop API use the offscreen DC path.
use super::*;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_NOINTERFACE, REGDB_E_CLASSNOTREG},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice, IDXGISurface1},
            Gdi::*,
        },
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
        UI::WindowsAndMessaging::*,
    },
};
const BGRA: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub(super) enum Source {
    Graphics(Graphics),
    Snapshot(Snapshot),
}
pub(super) enum Update {
    Resized(SizeInt32),
    Texture(ID3D11Texture2D, Option<Direct3D11CaptureFrame>),
}

impl Source {
    pub fn new(device: &ID3D11Device, display: Display, fps: u32) -> WinResult<(Self, SizeInt32)> {
        let factory =
            match windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>() {
                Ok(factory) => factory,
                Err(e) if matches!(e.code(), E_NOINTERFACE | REGDB_E_CLASSNOTREG) => {
                    return Ok((
                        Self::Snapshot(Snapshot::new(device, display)?),
                        size(display),
                    ));
                }
                Err(e) => return Err(e),
            };
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(E_FAIL.into());
        }
        let direct: IDirect3DDevice = unsafe {
            CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?
        };
        let item: GraphicsCaptureItem =
            unsafe { factory.CreateForMonitor(HMONITOR(display.id as usize as _))? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&direct, BGRA, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // The OS composites the cursor exactly once, including shape and hotspot
        // updates. Never redraw it on top of the previously captured surface.
        let _ = session.SetIsCursorCaptureEnabled(true);
        let interval = Duration::from_nanos(1_000_000_000 / u64::from(fps));
        if let Ok(span) = interval.try_into() {
            let _ = session.SetMinUpdateInterval(span);
        }
        let closed = Arc::new(AtomicBool::new(false));
        let stop = closed.clone();
        let listener = item.Closed(&TypedEventHandler::new(move |_, _| {
            stop.store(true, Ordering::Release);
            Ok(())
        }))?;
        let graphics = Graphics {
            direct,
            pool,
            session,
            item,
            closed,
            listener,
        };
        graphics.session.StartCapture()?;
        Ok((Self::Graphics(graphics), size))
    }
    pub fn next(&mut self, device: &ID3D11Device, current: SizeInt32) -> WinResult<Option<Update>> {
        match self {
            Self::Graphics(g) => g.next(current),
            Self::Snapshot(s) => s.next(device).map(Some),
        }
    }
}

pub(super) struct Graphics {
    direct: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    item: GraphicsCaptureItem,
    closed: Arc<AtomicBool>,
    listener: i64,
}
impl Graphics {
    pub fn refresh(&self, size: SizeInt32) -> WinResult<()> {
        self.pool.Recreate(&self.direct, BGRA, 2, size)
    }
    fn next(&self, current: SizeInt32) -> WinResult<Option<Update>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(E_FAIL.into());
        }
        // Keep the most recent complete surface when the network was slow.
        let mut frame = self.pool.TryGetNextFrame().ok();
        if frame.is_some()
            && let Ok(newer) = self.pool.TryGetNextFrame()
        {
            frame = Some(newer);
        }
        let Some(frame) = frame else { return Ok(None) };
        let size = frame.ContentSize()?;
        if size.Width < 2 || size.Height < 2 {
            return Ok(None);
        }
        if size != current {
            frame.Close()?;
            self.pool.Recreate(&self.direct, BGRA, 2, size)?;
            return Ok(Some(Update::Resized(size)));
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        Ok(Some(Update::Texture(
            unsafe { access.GetInterface()? },
            Some(frame),
        )))
    }
}
impl Drop for Graphics {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.listener);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn size(display: Display) -> SizeInt32 {
    SizeInt32 {
        Width: display.width as i32,
        Height: display.height as i32,
    }
}

pub(super) struct Snapshot {
    display: Display,
    texture: ID3D11Texture2D,
    surface: IDXGISurface1,
}
impl Snapshot {
    fn new(device: &ID3D11Device, display: Display) -> WinResult<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: display.width,
            Height: display.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        }
        let texture = texture.ok_or(E_FAIL)?;
        Ok(Self {
            display,
            surface: texture.cast()?,
            texture,
        })
    }
    fn next(&mut self, device: &ID3D11Device) -> WinResult<Update> {
        let d = Desktop::find(self.display.id).map_err(|_| E_FAIL)?;
        if d != self.display {
            *self = Self::new(device, d)?;
            return Ok(Update::Resized(size(d)));
        }
        // Always replace the entire offscreen surface before painting a cursor.
        // Never erase the previous cursor on the live desktop or reuse its pixels.
        unsafe {
            let target = self.surface.GetDC(true)?;
            let desktop = GetDC(None);
            let copied = BitBlt(
                target,
                0,
                0,
                d.width as i32,
                d.height as i32,
                Some(desktop),
                d.left,
                d.top,
                SRCCOPY,
            );
            let _ = ReleaseDC(None, desktop);
            if copied.is_ok() {
                draw_cursor(target, d);
            }
            self.surface.ReleaseDC(None)?;
            copied?;
        }
        Ok(Update::Texture(self.texture.clone(), None))
    }
}
fn draw_cursor(dc: HDC, display: Display) {
    let mut cursor = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetCursorInfo(&mut cursor).is_err() || cursor.flags != CURSOR_SHOWING {
            return;
        }
        let icon = HICON(cursor.hCursor.0);
        let mut info = ICONINFO::default();
        if GetIconInfo(icon, &mut info).is_err() {
            return;
        }
        let x = cursor.ptScreenPos.x - display.left - info.xHotspot as i32;
        let y = cursor.ptScreenPos.y - display.top - info.yHotspot as i32;
        let _ = DrawIconEx(dc, x, y, icon, 0, 0, 0, None, DI_NORMAL);
        for bitmap in [info.hbmMask, info.hbmColor] {
            if !bitmap.is_invalid() {
                let _ = DeleteObject(bitmap.into());
            }
        }
    }
}
