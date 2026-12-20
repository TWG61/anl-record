//! Borderless background Window Capture via `PrintWindow(PW_RENDERFULLCONTENT)`.
//!
//! - Strictly NO yellow capture border on Windows 10 or 11 (never uses WGC).
//! - Continues capturing the target window cleanly in the background even when
//!   Alt+Tabbed or covered by overlapping windows (DWM renders that specific
//!   window's own composition surface).
//! - If the target window is minimized to taskbar (`IsIconic`), holds the last
//!   valid frame instead of turning black.

use crate::Poll;
use anl_core::{Error, Result};
use anl_gpu::GpuContext;
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetForegroundWindow, GetIconInfo, GetWindowRect, IsIconic, IsWindow, CURSORINFO,
    CURSOR_SHOWING, DI_NORMAL, ICONINFO,
};

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdcblt: HDC, nflags: u32) -> i32;
}

pub struct BorderlessWindowCapture {
    hwnd: HWND,
    gpu: GpuContext,
    tex: ID3D11Texture2D,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    dib_w: u32,
    dib_h: u32,
    pub width: u32,
    pub height: u32,
    pub capture_cursor: bool,
    pub has_frame: bool,
    dirty: bool,
}

unsafe impl Send for BorderlessWindowCapture {}

impl BorderlessWindowCapture {
    pub fn new(gpu: &GpuContext, hwnd_raw: isize, capture_cursor: bool) -> Result<Self> {
        let hwnd = HWND(hwnd_raw as *mut _);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Err(Error::msg(anl_core::i18n::tr(anl_core::i18n::Text::WindowGone)));
        }
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|e| Error::Win(format!("GetWindowRect: {e}")))?;
        let width = ((rect.right - rect.left).max(64) as u32) & !1;
        let height = ((rect.bottom - rect.top).max(64) as u32) & !1;

        let tex = gpu.create_bgra_texture(width, height)?;
        let (mem_dc, dib, old_obj, bits) = create_bgra_dib(width, height)?;

        Ok(Self {
            hwnd,
            gpu: gpu.clone(),
            tex,
            mem_dc,
            dib,
            old_obj,
            bits,
            dib_w: width,
            dib_h: height,
            width,
            height,
            capture_cursor,
            has_frame: false,
            dirty: true,
        })
    }

    pub fn prepare_frame(&mut self) -> (&ID3D11Texture2D, bool) {
        let d = self.dirty;
        self.dirty = false;
        (&self.tex, d)
    }

    pub fn poll(&mut self, _timeout_ms: u32) -> Result<Poll> {
        unsafe {
            if !IsWindow(Some(self.hwnd)).as_bool() {
                return Ok(Poll::Lost);
            }
            // If user explicitly minimized window to taskbar, keep last valid frame (never black).
            if IsIconic(self.hwnd).as_bool() {
                return Ok(Poll::NoChange);
            }

            let mut rect = RECT::default();
            if GetWindowRect(self.hwnd, &mut rect).is_err() {
                return Ok(Poll::NoChange);
            }
            let cur_w = ((rect.right - rect.left).max(16) as u32) & !1;
            let cur_h = ((rect.bottom - rect.top).max(16) as u32) & !1;

            // Follow the window when it is resized; the engine rescales the picture.
            if cur_w != self.dib_w || cur_h != self.dib_h {
                if let (Ok((ndc, ndib, nold, nbits)), Ok(ntex)) =
                    (create_bgra_dib(cur_w, cur_h), self.gpu.create_bgra_texture(cur_w, cur_h))
                {
                    self.tex = ntex;
                    self.width = cur_w;
                    self.height = cur_h;
                    SelectObject(self.mem_dc, self.old_obj);
                    let _ = DeleteObject(self.dib.into());
                    let _ = DeleteDC(self.mem_dc);
                    self.mem_dc = ndc;
                    self.dib = ndib;
                    self.old_obj = nold;
                    self.bits = nbits;
                    self.dib_w = cur_w;
                    self.dib_h = cur_h;
                }
            }

            let ok = PrintWindow(self.hwnd, self.mem_dc, PW_RENDERFULLCONTENT) != 0;
            if !ok {
                return Ok(Poll::NoChange);
            }

            // Draw live mouse cursor if inside this window and window is active foreground.
            if self.capture_cursor && GetForegroundWindow() == self.hwnd {
                draw_cursor_on_dc(self.mem_dc, rect.left, rect.top, self.dib_w, self.dib_h);
            }

            let copy_w = self.dib_w.min(self.width);
            let copy_h = self.dib_h.min(self.height);
            let region = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: copy_w,
                bottom: copy_h,
                back: 1,
            };
            self.gpu.context.UpdateSubresource(
                &self.tex,
                0,
                Some(&region),
                self.bits as *const c_void,
                self.dib_w * 4,
                0,
            );
            self.has_frame = true;
            self.dirty = true;
            Ok(Poll::NewFrame)
        }
    }
}

impl Drop for BorderlessWindowCapture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

pub(crate) fn create_bgra_dib(width: u32, height: u32) -> Result<(HDC, HBITMAP, HGDIOBJ, *mut u8)> {
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err(Error::Win("CreateCompatibleDC failed".into()));
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| Error::Win(format!("CreateDIBSection: {e}")))?;
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            return Err(Error::Win("CreateDIBSection returned null bits".into()));
        }
        let old = SelectObject(mem_dc, dib.into());
        Ok((mem_dc, dib, old, bits as *mut u8))
    }
}

unsafe fn draw_cursor_on_dc(hdc: HDC, origin_x: i32, origin_y: i32, w: u32, h: u32) {
    let mut ci = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if GetCursorInfo(&mut ci).is_err() || (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.is_invalid() {
        return;
    }
    let mut hot_x = 0i32;
    let mut hot_y = 0i32;
    let mut ii = ICONINFO::default();
    if GetIconInfo(ci.hCursor.into(), &mut ii).is_ok() {
        hot_x = ii.xHotspot as i32;
        hot_y = ii.yHotspot as i32;
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
    }
    let x = ci.ptScreenPos.x - origin_x - hot_x;
    let y = ci.ptScreenPos.y - origin_y - hot_y;
    if x >= -64 && y >= -64 && x < w as i32 + 64 && y < h as i32 + 64 {
        let _ = DrawIconEx(hdc, x, y, ci.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
    }
}
