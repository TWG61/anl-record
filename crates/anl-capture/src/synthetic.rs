//! Synthetic animated/static GPU test source for headless benchmarks & CI.

use crate::Poll;
use anl_core::Result;
use anl_gpu::GpuContext;
use windows::Win32::Graphics::Direct3D11::*;

pub struct SyntheticCapture {
    context: ID3D11DeviceContext,
    tex: ID3D11Texture2D,
    pattern: Vec<u32>,
    pub width: u32,
    pub height: u32,
    pub has_frame: bool,
    dirty: bool,
    t: u32,
    static_mode: bool,
}

impl SyntheticCapture {
    pub fn new(gpu: &GpuContext, width: u32, height: u32) -> Result<Self> {
        let tex = gpu.create_bgra_texture(width, height)?;
        let pw = (width * 2) as usize;
        let mut pattern = vec![0u32; pw * height as usize];
        // Clean desktop-like gradient + soft grid (no artificial random static noise).
        for y in 0..height as usize {
            for x in 0..pw {
                let grid = if x % 96 == 0 || y % 96 == 0 { 36 } else { 0 };
                let checker = (((x / 96) + (y / 96)) & 1) as u32 * 28;
                let b = ((x * 180 / pw) as u32 + 24 + grid).min(255);
                let g = ((y * 160 / height as usize) as u32 + 18 + grid).min(255);
                let r = (20 + checker + grid).min(255);
                pattern[y * pw + x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
        Ok(Self {
            context: gpu.context.clone(),
            tex,
            pattern,
            width,
            height,
            has_frame: false,
            dirty: true,
            t: 0,
            static_mode: std::env::var_os("ANL_SYNTH_STATIC").is_some(),
        })
    }

    pub fn prepare_frame(&mut self) -> (&ID3D11Texture2D, bool) {
        let d = self.dirty;
        self.dirty = false;
        (&self.tex, d)
    }

    pub fn poll(&mut self, _timeout_ms: u32) -> Result<Poll> {
        if self.static_mode && self.has_frame {
            return Ok(Poll::NoChange);
        }
        let pw = self.width as usize * 2;
        let shift = (self.t as usize * 7) % self.width as usize;
        unsafe {
            self.context.UpdateSubresource(
                &self.tex,
                0,
                None,
                self.pattern.as_ptr().add(shift) as *const std::ffi::c_void,
                (pw * 4) as u32,
                0,
            );
        }
        self.t = self.t.wrapping_add(1);
        self.has_frame = true;
        self.dirty = true;
        Ok(Poll::NewFrame)
    }
}
