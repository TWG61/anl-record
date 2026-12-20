//! Zero-copy DXGI Desktop Duplication with pure-GPU cursor compositing and
//! dirty-frame skipping (ZERO `GetDC` CPU readbacks, ZERO GPU stalls).

use crate::Poll;
use anl_core::Result;
use anl_gpu::{win_err, CursorSnapshot, GpuContext, GpuCursorOverlay};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;

pub struct DxgiCapture {
    gpu: GpuContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    /// Clean desktop image (without cursor), strictly GPU resident.
    raw_frame: ID3D11Texture2D,
    /// GPU render target where the cached 64×64 cursor sprite is alpha-blended.
    composited: Option<ID3D11Texture2D>,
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
            win_err(
                "DuplicateOutput (ekran kilitli olabilir veya başka bir uygulama erişimi engelliyor)",
                e,
            )
        })?;
        let desc = unsafe { dup.GetDesc() };
        let (width, height) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        let (raw_frame, composited, cursor_overlay) = Self::surfaces(gpu, width, height, capture_cursor)?;
        Ok(Self {
            gpu: gpu.clone(),
            output,
            dup: Some(dup),
            raw_frame,
            composited,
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

    #[allow(clippy::type_complexity)]
    fn surfaces(
        gpu: &GpuContext,
        width: u32,
        height: u32,
        capture_cursor: bool,
    ) -> Result<(ID3D11Texture2D, Option<ID3D11Texture2D>, Option<GpuCursorOverlay>)> {
        let raw_frame = gpu.create_bgra_texture(width, height)?;
        let (composited, cursor_overlay) = if capture_cursor {
            match gpu.create_bgra_texture(width, height).and_then(|t| {
                let ov = GpuCursorOverlay::new(gpu, &t)?;
                Ok((t, ov))
            }) {
                Ok((t, ov)) => (Some(t), Some(ov)),
                Err(e) => {
                    log::warn!("GPU cursor shader unavailable ({e}); continuing without cursor");
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        Ok((raw_frame, composited, cursor_overlay))
    }

    /// Composite the cursor on GPU ONLY when the desktop or cursor changed.
    /// Returns `(texture, changed)` so the downstream NV12 converter can skip
    /// shader/VP work on unchanged frames. When the cursor is hidden (e.g. FPS games),
    /// skips the second BGRA texture copy completely!
    pub fn prepare_frame(&mut self) -> (&ID3D11Texture2D, bool) {
        if self.capture_cursor {
            if let (Some(comp), Some(ov)) = (&self.composited, &mut self.cursor_overlay) {
                let snap = GpuCursorOverlay::query_cursor(self.origin_x, self.origin_y, self.width, self.height);
                if !snap.visible {
                    let changed = self.desktop_dirty || self.last_cursor.visible;
                    self.last_cursor = snap;
                    self.desktop_dirty = false;
                    return (&self.raw_frame, changed);
                }
                let changed = self.desktop_dirty || snap != self.last_cursor;
                if changed {
                    unsafe { self.gpu.context.CopyResource(comp, &self.raw_frame) };
                    ov.draw(snap);
                    self.last_cursor = snap;
                    self.desktop_dirty = false;
                }
                return (comp, changed);
            }
        }
        let changed = self.desktop_dirty;
        self.desktop_dirty = false;
        (&self.raw_frame, changed)
    }

    /// Non-blocking drain of DXGI Desktop Duplication up to 4 pending frames so
    /// high-refresh monitors (144–240 Hz) never lag behind with stale queued frames,
    /// performing only ONE GPU `CopyResource` for the newest desktop image.
    pub fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        let Some(dup) = self.dup.as_ref() else {
            return Ok(Poll::Lost);
        };
        let mut got_new = false;
        let mut wait = timeout_ms;
        for _ in 0..4 {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let r = unsafe { dup.AcquireNextFrame(wait, &mut info, &mut resource) };
            wait = 0; // subsequent drain checks are strictly non-blocking
            match r {
                Ok(()) => {
                    let image_changed = info.LastPresentTime != 0 || !self.has_frame;
                    if image_changed {
                        if let Some(res) = resource {
                            match res.cast::<ID3D11Texture2D>() {
                                Ok(tex) => {
                                    unsafe { self.gpu.context.CopyResource(&self.raw_frame, &tex) };
                                    self.has_frame = true;
                                    self.desktop_dirty = true;
                                    got_new = true;
                                }
                                Err(e) => {
                                    unsafe {
                                        let _ = dup.ReleaseFrame();
                                    }
                                    return Err(win_err("cast desktop resource", e));
                                }
                            }
                        }
                    }
                    unsafe {
                        let _ = dup.ReleaseFrame();
                    }
                    if !image_changed {
                        break;
                    }
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => break,
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                    self.dup = None;
                    return Ok(Poll::Lost);
                }
                Err(e) => return Err(win_err("AcquireNextFrame", e)),
            }
        }
        Ok(if got_new { Poll::NewFrame } else { Poll::NoChange })
    }

    pub fn reacquire(&mut self) -> Result<bool> {
        match unsafe { self.output.DuplicateOutput(&self.gpu.device) } {
            Ok(dup) => {
                let d = unsafe { dup.GetDesc() };
                let (w, h) = (d.ModeDesc.Width, d.ModeDesc.Height);
                if (w, h) != (self.width, self.height) {
                    log::info!("display resolution changed: {}x{} -> {w}x{h}", self.width, self.height);
                    let (raw, comp, overlay) = Self::surfaces(&self.gpu, w, h, self.capture_cursor)?;
                    self.raw_frame = raw;
                    self.composited = comp;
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
