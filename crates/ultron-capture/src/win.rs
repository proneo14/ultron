//! Windows capture backends: Windows.Graphics.Capture and GDI.

use std::sync::Once;
use std::time::{Duration, Instant};

use image::RgbaImage;
use windows::core::{factory, Interface, BOOL};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, GetWindowDC, MonitorFromWindow,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsIconic, IsWindow, MONITORINFOF_PRIMARY, PW_RENDERFULLCONTENT,
};

use crate::frame::{Backend, Frame, MonitorInfo, Target};
use crate::{CaptureError, Result};

/// How long to wait for the first WGC frame.
const WGC_TIMEOUT: Duration = Duration::from_millis(1500);

static DPI_ONCE: Once = Once::new();

pub(crate) fn enable_dpi_awareness() {
    DPI_ONCE.call_once(|| {
        // SAFETY: plain Win32 call with a predefined constant; fails harmlessly
        // (access denied) if the awareness was already set by a manifest or call.
        let r =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if let Err(e) = r {
            tracing::debug!("SetProcessDpiAwarenessContext: {e}");
        }
    });
}

fn os(context: &'static str) -> impl FnOnce(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Os {
        context,
        message: e.message(),
    }
}

/// A monitor with its handle (handles are not Send, so this stays private).
struct Mon {
    handle: HMONITOR,
    rect: RECT,
    primary: bool,
}

unsafe extern "system" fn enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the `&mut Vec<HMONITOR>` passed by `enum_monitors`,
    // which outlives the synchronous EnumDisplayMonitors call.
    let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    list.push(hmon);
    BOOL(1)
}

fn enum_monitors() -> Result<Vec<Mon>> {
    enable_dpi_awareness();
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which lives across the call.
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut handles as *mut _ as isize),
        )
    };
    if !ok.as_bool() {
        return Err(CaptureError::Os {
            context: "EnumDisplayMonitors",
            message: "failed".into(),
        });
    }
    let mut out = Vec::with_capacity(handles.len());
    for handle in handles {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a properly sized MONITORINFO; handle came from the enumeration.
        if unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
            out.push(Mon {
                handle,
                rect: info.rcMonitor,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
    }
    Ok(out)
}

fn dpi_scale(hmon: HMONITOR) -> f32 {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: out-pointers are valid locals.
    match unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
        Ok(()) if x > 0 => x as f32 / 96.0,
        _ => 1.0,
    }
}

pub(crate) fn monitors() -> Result<Vec<MonitorInfo>> {
    Ok(enum_monitors()?
        .into_iter()
        .enumerate()
        .map(|(index, m)| MonitorInfo {
            index,
            x: m.rect.left,
            y: m.rect.top,
            width: (m.rect.right - m.rect.left).max(0) as u32,
            height: (m.rect.bottom - m.rect.top).max(0) as u32,
            dpi_scale: dpi_scale(m.handle),
            primary: m.primary,
        })
        .collect())
}

/// Resolved capture target.
enum Resolved {
    Monitor { handle: HMONITOR, rect: RECT },
    Window { hwnd: HWND, rect: RECT },
}

fn resolve(target: Target) -> Result<Resolved> {
    match target {
        Target::PrimaryMonitor | Target::Monitor(_) => {
            let mons = enum_monitors()?;
            let m = match target {
                Target::Monitor(i) => mons
                    .into_iter()
                    .nth(i)
                    .ok_or(CaptureError::NoSuchMonitor(i))?,
                _ => mons
                    .into_iter()
                    .find(|m| m.primary)
                    .ok_or(CaptureError::NoSuchMonitor(0))?,
            };
            Ok(Resolved::Monitor {
                handle: m.handle,
                rect: m.rect,
            })
        }
        Target::Window(raw) => {
            enable_dpi_awareness();
            let hwnd = HWND(raw as *mut _);
            // SAFETY: IsWindow accepts any value and just validates it.
            if raw == 0 || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return Err(CaptureError::InvalidWindow(raw));
            }
            // SAFETY: valid hwnd checked above.
            if unsafe { IsIconic(hwnd) }.as_bool() {
                return Err(CaptureError::EmptyArea(0, 0));
            }
            Ok(Resolved::Window {
                hwnd,
                rect: window_rect(hwnd)?,
            })
        }
    }
}

/// Visible window bounds (without the invisible resize border), falling back
/// to GetWindowRect.
fn window_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a RECT and the size passed matches it.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() || rect.right <= rect.left {
        // SAFETY: `rect` is a valid out-pointer.
        unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(os("GetWindowRect"))?;
    }
    Ok(rect)
}

pub(crate) fn capture(target: Target, backend: Backend) -> Result<Frame> {
    let resolved = resolve(target)?;
    let (rect, hmon) = match &resolved {
        Resolved::Monitor { handle, rect } => (*rect, *handle),
        // SAFETY: valid hwnd (checked in `resolve`).
        Resolved::Window { hwnd, rect } => (*rect, unsafe {
            MonitorFromWindow(*hwnd, MONITOR_DEFAULTTONEAREST)
        }),
    };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Err(CaptureError::EmptyArea(w, h));
    }
    let scale = dpi_scale(hmon);

    let (image, used) = match backend {
        Backend::Gdi => (gdi(&resolved)?, Backend::Gdi),
        Backend::Wgc => (wgc(&resolved)?, Backend::Wgc),
        Backend::Auto => match wgc(&resolved) {
            Ok(img) => (img, Backend::Wgc),
            Err(e) => {
                tracing::debug!("Windows.Graphics.Capture failed ({e}), using GDI");
                (gdi(&resolved)?, Backend::Gdi)
            }
        },
    };
    Ok(Frame {
        image,
        origin_x: rect.left,
        origin_y: rect.top,
        dpi_scale: scale,
        backend: used,
    })
}

// ---------------------------------------------------------------------------
// Windows.Graphics.Capture

thread_local! {
    /// D3D devices reused by later WGC captures on the same thread.
    static DEVICES: std::cell::RefCell<Option<(ID3D11Device, IDirect3DDevice)>> =
        const { std::cell::RefCell::new(None) };
}

fn d3d_devices() -> Result<(ID3D11Device, IDirect3DDevice)> {
    if let Some(pair) = DEVICES.with(|d| d.borrow().clone()) {
        return Ok(pair);
    }
    let mut device: Option<ID3D11Device> = None;
    // SAFETY: standard device creation with valid out-pointer.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    }
    .map_err(os("D3D11CreateDevice"))?;
    let device = device.ok_or(CaptureError::Os {
        context: "D3D11CreateDevice",
        message: "no device".into(),
    })?;
    let dxgi: IDXGIDevice = device.cast().map_err(os("IDXGIDevice"))?;
    // SAFETY: `dxgi` is a valid DXGI device.
    let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .and_then(|i| i.cast())
        .map_err(os("CreateDirect3D11DeviceFromDXGIDevice"))?;
    let pair = (device, d3d);
    DEVICES.with(|d| *d.borrow_mut() = Some(pair.clone()));
    Ok(pair)
}

fn wgc(target: &Resolved) -> Result<RgbaImage> {
    // SAFETY: initialising the WinRT apartment for this thread. S_FALSE or
    // RPC_E_CHANGED_MODE (already initialised) are fine and ignored.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

    let (device, d3d) = d3d_devices()?;

    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(os("GraphicsCaptureItem factory"))?;
    // SAFETY: handles were validated by `resolve`.
    let item: GraphicsCaptureItem = match target {
        Resolved::Monitor { handle, .. } => unsafe { interop.CreateForMonitor(*handle) },
        Resolved::Window { hwnd, .. } => unsafe { interop.CreateForWindow(*hwnd) },
    }
    .map_err(os("CreateCaptureItem"))?;
    let size = item.Size().map_err(os("GraphicsCaptureItem::Size"))?;
    if size.Width <= 0 || size.Height <= 0 {
        return Err(CaptureError::EmptyArea(size.Width, size.Height));
    }

    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &d3d,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )
    .map_err(os("CreateFreeThreaded"))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(os("CreateCaptureSession"))?;
    // Not available on all Windows 10 builds; best effort.
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture().map_err(os("StartCapture"))?;

    let deadline = Instant::now() + WGC_TIMEOUT;
    let frame = loop {
        if let Ok(f) = pool.TryGetNextFrame() {
            break Some(f);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let result = match frame {
        Some(frame) => read_frame(&device, &frame),
        None => Err(CaptureError::Timeout),
    };
    let _ = session.Close();
    let _ = pool.Close();
    result
}

fn read_frame(
    device: &ID3D11Device,
    frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
) -> Result<RgbaImage> {
    let content = frame.ContentSize().map_err(os("ContentSize"))?;
    let surface = frame.Surface().map_err(os("Surface"))?;
    let access: IDirect3DDxgiInterfaceAccess =
        surface.cast().map_err(os("IDirect3DDxgiInterfaceAccess"))?;
    // SAFETY: the WGC surface is backed by an ID3D11Texture2D.
    let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(os("GetInterface"))?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: valid out-pointer.
    unsafe { texture.GetDesc(&mut desc) };
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;
    let mut staging: Option<ID3D11Texture2D> = None;
    // SAFETY: `desc` describes a valid staging texture; out-pointer valid.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging)) }
        .map_err(os("CreateTexture2D"))?;
    let staging = staging.ok_or(CaptureError::Os {
        context: "CreateTexture2D",
        message: "no texture".into(),
    })?;
    // SAFETY: device is valid.
    let ctx = unsafe { device.GetImmediateContext() }.map_err(os("GetImmediateContext"))?;
    // SAFETY: both textures have identical size and format.
    unsafe { ctx.CopyResource(&staging, &texture) };

    let w = (content.Width.max(0) as u32).min(desc.Width);
    let h = (content.Height.max(0) as u32).min(desc.Height);
    if w == 0 || h == 0 {
        return Err(CaptureError::EmptyArea(content.Width, content.Height));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging texture has CPU read access.
    unsafe { ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.map_err(os("Map"))?;
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let pitch = mapped.RowPitch as usize;
    let row_bytes = (w as usize) * 4;
    for y in 0..h as usize {
        // SAFETY: the mapped texture is desc.Height rows of RowPitch bytes,
        // and y < h <= desc.Height, row_bytes <= desc.Width * 4 <= RowPitch.
        let src = unsafe {
            std::slice::from_raw_parts((mapped.pData as *const u8).add(y * pitch), row_bytes)
        };
        bgra_to_rgba(src, &mut out[y * row_bytes..(y + 1) * row_bytes]);
    }
    // SAFETY: matches the Map above.
    unsafe { ctx.Unmap(&staging, 0) };
    RgbaImage::from_raw(w, h, out).ok_or(CaptureError::InvalidArgument("pixel buffer size"))
}

fn bgra_to_rgba(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 255;
    }
}

// ---------------------------------------------------------------------------
// GDI fallback

/// Releases GDI objects on drop.
struct GdiGuard {
    src_hwnd: Option<HWND>,
    src_dc: HDC,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}

impl Drop for GdiGuard {
    fn drop(&mut self) {
        // SAFETY: all handles were created in `gdi` and are released once here.
        unsafe {
            if !self.old.is_invalid() {
                SelectObject(self.mem_dc, self.old);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.src_dc.is_invalid() {
                ReleaseDC(self.src_hwnd, self.src_dc);
            }
        }
    }
}

fn gdi(target: &Resolved) -> Result<RgbaImage> {
    let (src_hwnd, rect) = match target {
        Resolved::Monitor { rect, .. } => (None, *rect),
        Resolved::Window { hwnd, .. } => {
            let mut r = RECT::default();
            // SAFETY: valid hwnd and out-pointer.
            unsafe { GetWindowRect(*hwnd, &mut r) }.map_err(os("GetWindowRect"))?;
            (Some(*hwnd), r)
        }
    };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Err(CaptureError::EmptyArea(w, h));
    }
    // SAFETY: GDI handle creation; every handle is owned by the guard.
    let mut g = unsafe {
        let src_dc = match src_hwnd {
            Some(hw) => GetWindowDC(Some(hw)),
            None => GetDC(None),
        };
        GdiGuard {
            src_hwnd,
            src_dc,
            mem_dc: HDC::default(),
            bitmap: HBITMAP::default(),
            old: HGDIOBJ::default(),
        }
    };
    if g.src_dc.is_invalid() {
        return Err(CaptureError::Os {
            context: "GetDC",
            message: "failed".into(),
        });
    }
    // SAFETY: src_dc is valid; results are checked and owned by the guard.
    unsafe {
        g.mem_dc = CreateCompatibleDC(Some(g.src_dc));
        g.bitmap = CreateCompatibleBitmap(g.src_dc, w, h);
        if g.mem_dc.is_invalid() || g.bitmap.is_invalid() {
            return Err(CaptureError::Os {
                context: "CreateCompatibleBitmap",
                message: "failed".into(),
            });
        }
        g.old = SelectObject(g.mem_dc, g.bitmap.into());
    }
    match src_hwnd {
        // SAFETY: valid DCs of the right size.
        None => unsafe {
            BitBlt(
                g.mem_dc,
                0,
                0,
                w,
                h,
                Some(g.src_dc),
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(os("BitBlt"))?,
        Some(hw) => {
            // SAFETY: valid window and memory DC.
            let ok = unsafe { PrintWindow(hw, g.mem_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) };
            if !ok.as_bool() {
                return Err(CaptureError::Os {
                    context: "PrintWindow",
                    message: "failed".into(),
                });
            }
        }
    }
    // GetDIBits requires the bitmap not to be selected into a DC.
    // SAFETY: restoring the original object selected above.
    unsafe { SelectObject(g.mem_dc, g.old) };
    g.old = HGDIOBJ::default();

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    // SAFETY: `buf` holds exactly h rows of w 32-bit pixels (no padding at 32 bpp).
    let lines = unsafe {
        GetDIBits(
            g.mem_dc,
            g.bitmap,
            0,
            h as u32,
            Some(buf.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines != h {
        return Err(CaptureError::Os {
            context: "GetDIBits",
            message: format!("read {lines} of {h} lines"),
        });
    }
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    let full = RgbaImage::from_raw(w as u32, h as u32, buf)
        .ok_or(CaptureError::InvalidArgument("pixel buffer size"))?;
    match target {
        // Crop the full window rect to the visible bounds the frame origin uses.
        Resolved::Window { rect: vis, .. } => {
            let x = (vis.left - rect.left).clamp(0, w) as u32;
            let y = (vis.top - rect.top).clamp(0, h) as u32;
            let cw = (vis.right - vis.left).clamp(0, w - x as i32) as u32;
            let ch = (vis.bottom - vis.top).clamp(0, h - y as i32) as u32;
            if cw == 0 || ch == 0 {
                return Err(CaptureError::EmptyArea(cw as i32, ch as i32));
            }
            if (x, y, cw, ch) == (0, 0, w as u32, h as u32) {
                Ok(full)
            } else {
                Ok(image::imageops::crop_imm(&full, x, y, cw, ch).to_image())
            }
        }
        Resolved::Monitor { .. } => Ok(full),
    }
}

#[cfg(test)]
mod tests {
    use super::bgra_to_rgba;

    #[test]
    fn bgra_conversion_swaps_and_sets_alpha() {
        let src = [1u8, 2, 3, 0, 10, 20, 30, 7];
        let mut dst = [0u8; 8];
        bgra_to_rgba(&src, &mut dst);
        assert_eq!(dst, [3, 2, 1, 255, 30, 20, 10, 255]);
    }
}
