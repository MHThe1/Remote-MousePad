//! Fast screen capture for video. Desktop Duplication hands over each new picture as the graphics
//! card shows it and says when nothing changed; where it isn't available (rotated monitors, some
//! virtual displays) frames are copied the slower way the JPEG stream uses.

use super::nv12::{convert, Nv12, Order, Pixels};
use crate::input_handler::MonitorRect;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{E_ACCESSDENIED, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

#[derive(Debug, PartialEq)]
pub enum Grab {
    /// The picture changed and was written to the frame.
    New,
    Unchanged,
    /// Windows is hiding the screen (lock screen, admin prompt).
    Blocked,
    /// The monitor was unplugged or changed resolution; start over.
    Gone,
}

pub struct ScreenSource {
    rect: MonitorRect,
    monitor_index: usize,
    kind: Kind,
}

enum Kind {
    Fast(Duplication),
    Slow(SlowCapture),
    /// Access was lost; `since` when.
    Lost { since: Instant },
}

/// How long to keep asking for fast capture before settling for the slow way. Another stream of
/// the same monitor (just being replaced) blocks it for a moment.
const REOPEN_PATIENCE: Duration = Duration::from_millis(1500);

impl ScreenSource {
    pub fn new(rect: MonitorRect, monitor_index: usize) -> Self {
        Self { rect, monitor_index, kind: Kind::Lost { since: Instant::now() } }
    }

    /// Wait up to `wait` for the screen to change and write it to `out`, scaled to its size.
    pub fn grab(&mut self, wait: Duration, out: &mut Nv12) -> Grab {
        match &mut self.kind {
            Kind::Fast(fast) => match fast.grab(wait, out) {
                Ok(grab) => grab,
                // Access is lost for many ordinary reasons (admin prompt, full-screen game).
                Err(_) => {
                    self.kind = Kind::Lost { since: Instant::now() };
                    Grab::Unchanged
                }
            },
            Kind::Slow(slow) => slow.grab(wait, self.rect, out),
            Kind::Lost { since } => {
                let waited = since.elapsed();
                match Duplication::open(self.rect) {
                    Ok(Some(fast)) => self.kind = Kind::Fast(fast),
                    Ok(None) => return Grab::Gone,
                    Err(e) if e.code() == E_ACCESSDENIED => {
                        *since = Instant::now();
                        std::thread::sleep(wait.max(Duration::from_millis(100)));
                        return Grab::Blocked;
                    }
                    Err(e) if waited > REOPEN_PATIENCE => {
                        println!("[Video] Fast capture unavailable ({e}); using the slower way");
                        self.kind = Kind::Slow(SlowCapture::new(self.monitor_index));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
                Grab::Unchanged
            }
        }
    }
}

impl ScreenSource {
    /// Write the latest picture once more, to a frame of another size. False if there is none.
    pub fn redraw(&self, out: &mut Nv12) -> bool {
        match &self.kind {
            Kind::Fast(fast) => fast.staging.is_some() && unsafe { fast.read(out) }.is_ok(),
            Kind::Slow(slow) if !slow.previous.is_empty() => {
                slow.draw(self.rect, out);
                true
            }
            _ => false,
        }
    }
}

struct Duplication {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutputDuplication,
    /// CPU-readable copy of the latest picture.
    staging: Option<ID3D11Texture2D>,
    size: (u32, u32),
}

impl Duplication {
    /// Ok(None) if no monitor sits exactly at `rect` any more.
    fn open(rect: MonitorRect) -> windows::core::Result<Option<Self>> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut adapter_index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
                adapter_index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    let desc = output.GetDesc()?;
                    let c = desc.DesktopCoordinates;
                    let here = (c.left, c.top, c.right - c.left, c.bottom - c.top);
                    if here != (rect.x, rect.y, rect.width as i32, rect.height as i32) {
                        continue;
                    }
                    let upright = [DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED];
                    if !upright.contains(&desc.Rotation) {
                        // It would arrive sideways; let the slow way handle rotated monitors.
                        return Err(windows::core::Error::from_hresult(
                            windows::Win32::Graphics::Dxgi::DXGI_ERROR_UNSUPPORTED,
                        ));
                    }
                    let (device, context) = create_device(&adapter)?;
                    let output = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
                    let size = (rect.width, rect.height);
                    return Ok(Some(Self { device, context, output, staging: None, size }));
                }
            }
            Ok(None)
        }
    }

    fn grab(&mut self, wait: Duration, out: &mut Nv12) -> windows::core::Result<Grab> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            match self.output.AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut resource) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Grab::Unchanged),
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            // No present time: only the mouse pointer moved, which is sent separately.
            let copied = if info.LastPresentTime == 0 && self.staging.is_some() {
                Ok(false)
            } else {
                match &resource {
                    Some(r) => r.cast().and_then(|texture| self.copy(&texture)).map(|()| true),
                    None => Ok(false),
                }
            };
            self.output.ReleaseFrame()?;
            if !copied? {
                return Ok(Grab::Unchanged);
            }
            self.read(out)?;
            Ok(Grab::New)
        }
    }

    unsafe fn copy(&mut self, texture: &ID3D11Texture2D) -> windows::core::Result<()> {
        if self.staging.is_none() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || (desc.Width, desc.Height) != self.size {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Graphics::Dxgi::DXGI_ERROR_UNSUPPORTED,
                ));
            }
            desc.MipLevels = 1;
            desc.ArraySize = 1;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            self.device.CreateTexture2D(&desc, None, Some(&mut self.staging))?;
        }
        if let Some(staging) = &self.staging {
            self.context.CopyResource(staging, texture);
        }
        Ok(())
    }

    unsafe fn read(&self, out: &mut Nv12) -> windows::core::Result<()> {
        let Some(staging) = &self.staging else { return Ok(()) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let stride = mapped.RowPitch as usize;
        // The last row may end before a full stride does.
        let data = std::slice::from_raw_parts(
            mapped.pData as *const u8,
            stride * (height - 1) + width * 4,
        );
        convert(&Pixels { data, width, height, stride, order: Order::Bgra }, out);
        self.context.Unmap(staging, 0);
        Ok(())
    }
}

unsafe fn create_device(
    adapter: &IDXGIAdapter1,
) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    D3D11CreateDevice(
        adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )?;
    match (device, context) {
        (Some(d), Some(c)) => Ok((d, c)),
        _ => Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)),
    }
}

/// Copies the whole screen every time and compares it with the last copy.
struct SlowCapture {
    monitor: Option<xcap::Monitor>,
    previous: Vec<u8>,
}

impl SlowCapture {
    fn new(index: usize) -> Self {
        let monitor = xcap::Monitor::all().unwrap_or_default().into_iter().nth(index);
        Self { monitor, previous: Vec::new() }
    }

    fn grab(&mut self, wait: Duration, rect: MonitorRect, out: &mut Nv12) -> Grab {
        let Some(monitor) = &self.monitor else { return Grab::Gone };
        let started = Instant::now();
        let Ok(image) = monitor.capture_image() else {
            std::thread::sleep(wait.max(Duration::from_millis(100)));
            return Grab::Blocked;
        };
        let (width, height) = image.dimensions();
        if (width, height) != (rect.width, rect.height) {
            return Grab::Gone;
        }
        if *image.as_raw() == self.previous {
            std::thread::sleep(wait.saturating_sub(started.elapsed()));
            return Grab::Unchanged;
        }
        self.previous = image.into_raw();
        self.draw(rect, out);
        Grab::New
    }

    fn draw(&self, rect: MonitorRect, out: &mut Nv12) {
        let (width, height) = (rect.width as usize, rect.height as usize);
        let pixels =
            Pixels { data: &self.previous, width, height, stride: width * 4, order: Order::Rgba };
        convert(&pixels, out);
    }
}
