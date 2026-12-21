//! DXGI Desktop Duplication with the cursor drawn on the GPU.

use crate::Poll;
use anl_core::i18n::{tr, Text};
use anl_core::Result;
use anl_gpu::{win_err, CursorSnapshot, GpuContext, GpuCursorOverlay};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;

pub struct DxgiCapture {
    gpu: GpuContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    /// The only full-size copy of the desktop; the cursor is drawn straight onto it.
    canvas: ID3D11Texture2D,
    cursor_overlay: Option<GpuCursorOverlay>,
    last_cursor: CursorSnapshot,
    desktop_dirty: bool,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub capture_cursor: bool,
    pub has_frame: bool,
}

impl DxgiCapture {
    pub fn new(
        gpu: &GpuContext,
        output_index: u32,
        origin_x: i32,
        origin_y: i32,
        capture_cursor: bool,
    ) -> Result<Self> {
        let output = gpu.output1(output_index)?;
        let dup = unsafe { output.DuplicateOutput(&gpu.device) }.map_err(|e| {
            if e.code().0 == anl_gpu::SCREEN_ON_OTHER_GPU {
                anl_core::Error::msg(tr(Text::ScreenOnOtherGpu))
            } else {
                win_err(tr(Text::ScreenBlocked), e)
            }
        })?;
        let desc = unsafe { dup.GetDesc() };
        let (width, height) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        let (canvas, cursor_overlay) = Self::surfaces(gpu, width, height, capture_cursor)?;
        Ok(Self {
            gpu: gpu.clone(),
            output,
            dup: Some(dup),
            canvas,
            cursor_overlay,
            last_cursor: CursorSnapshot::default(),
            desktop_dirty: true,
            origin_x,
            origin_y,
            width,
            height,
            capture_cursor,
            has_frame: false,
        })
    }

    fn surfaces(
        gpu: &GpuContext,
        width: u32,
        height: u32,
        capture_cursor: bool,
    ) -> Result<(ID3D11Texture2D, Option<GpuCursorOverlay>)> {
        let canvas = gpu.create_bgra_texture(width, height)?;
        let overlay = if capture_cursor {
            GpuCursorOverlay::new(gpu, &canvas)
                .map_err(|e| log::warn!("GPU cursor shader unavailable ({e}); continuing without cursor"))
                .ok()
        } else {
            None
        };
        Ok((canvas, overlay))
    }

    /// The picture to encode, and whether it differs from the previous call.
    pub fn prepare_frame(&mut self) -> (&ID3D11Texture2D, bool) {
        let mut changed = std::mem::take(&mut self.desktop_dirty);
        if let Some(ov) = &mut self.cursor_overlay {
            let snap = GpuCursorOverlay::query_cursor(self.origin_x, self.origin_y, self.width, self.height);
            changed |= snap.visible != self.last_cursor.visible || (snap.visible && snap != self.last_cursor);
            if changed {
                ov.erase();
                ov.draw(snap);
                self.last_cursor = snap;
            }
        }
        (&self.canvas, changed)
    }

    /// Fetch the newest desktop image, if there is one. Windows merges everything that
    /// happened since the last call, so one request is always up to date.
    ///
    /// The frame is given back at once: holding it until the next call made that call come
    /// back empty every other time, which halved the frame rate.
    pub fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        let Some(dup) = self.dup.as_ref() else {
            return Ok(Poll::Lost);
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        match unsafe { dup.AcquireNextFrame(timeout_ms, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Poll::NoChange),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                self.dup = None;
                return Ok(Poll::Lost);
            }
            Err(e) => return Err(win_err("AcquireNextFrame", e)),
        }
        // Without a present time only the mouse moved.
        let image = resource.filter(|_| info.LastPresentTime != 0 || !self.has_frame);
        let copied = image.map(|res| {
            res.cast::<ID3D11Texture2D>()
                .map(|tex| unsafe { self.gpu.context.CopyResource(&self.canvas, &tex) })
        });
        let _ = unsafe { dup.ReleaseFrame() };
        match copied {
            None => Ok(Poll::NoChange),
            Some(Err(e)) => Err(win_err("cast desktop resource", e)),
            Some(Ok(())) => {
                if let Some(ov) = &mut self.cursor_overlay {
                    ov.forget();
                }
                self.has_frame = true;
                self.desktop_dirty = true;
                Ok(Poll::NewFrame)
            }
        }
    }

    pub fn reacquire(&mut self) -> Result<bool> {
        match unsafe { self.output.DuplicateOutput(&self.gpu.device) } {
            Ok(dup) => {
                let d = unsafe { dup.GetDesc() };
                let (w, h) = (d.ModeDesc.Width, d.ModeDesc.Height);
                if (w, h) != (self.width, self.height) {
                    log::info!("display resolution changed: {}x{} -> {w}x{h}", self.width, self.height);
                    let (canvas, overlay) = Self::surfaces(&self.gpu, w, h, self.capture_cursor)?;
                    self.canvas = canvas;
                    self.cursor_overlay = overlay;
                    (self.width, self.height) = (w, h);
                }
                self.dup = Some(dup);
                self.desktop_dirty = true;
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
}
