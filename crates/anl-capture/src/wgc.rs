//! Windows.Graphics.Capture (WGC) zero-copy Window Capture.
//!
//! Captures a specific application window directly into a D3D11 VRAM texture
//! without game hooking (safe with anti-cheat).

use crate::Poll;
use anl_core::{Error, Result};
use anl_gpu::{win_err, GpuContext};
use windows::core::Interface;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

pub struct WgcWindowCapture {
    hwnd: HWND,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame: ID3D11Texture2D,
    pool_w: i32,
    pool_h: i32,
    pub width: u32,
    pub height: u32,
    pub has_frame: bool,
    ro_init: bool,
}

impl WgcWindowCapture {
    pub fn new(gpu: &GpuContext, hwnd_raw: isize, capture_cursor: bool) -> Result<Self> {
        let hwnd = HWND(hwnd_raw as *mut _);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Err(Error::msg(anl_core::i18n::tr(anl_core::i18n::Text::WindowGone)));
        }

        let ro_init = unsafe { RoInitialize(RO_INIT_MULTITHREADED).is_ok() };

        let dxgi_dev: IDXGIDevice = gpu.device.cast().map_err(|e| win_err("IDXGIDevice", e))?;
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev) }
            .map_err(|e| win_err("CreateDirect3D11DeviceFromDXGIDevice", e))?;
        let winrt_device: IDirect3DDevice = inspectable
            .cast()
            .map_err(|e| win_err("cast IDirect3DDevice", e))?;

        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| win_err("IGraphicsCaptureItemInterop", e))?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }
            .map_err(|e| win_err("CreateForWindow (WGC)", e))?;

        let size = item.Size().map_err(|e| win_err("GraphicsCaptureItem::Size", e))?;
        let width = (size.Width.max(16) as u32) & !1;
        let height = (size.Height.max(16) as u32) & !1;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| win_err("CreateFreeThreaded", e))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| win_err("CreateCaptureSession", e))?;

        // Cursor toggle (supported Win10 2004+); border disable (Win11+, ignored on Win10).
        let _ = session.SetIsCursorCaptureEnabled(capture_cursor);
        let _ = session.SetIsBorderRequired(false);

        session
            .StartCapture()
            .map_err(|e| win_err("StartCapture", e))?;

        let frame = gpu.create_bgra_texture(width, height)?;
        Ok(Self {
            hwnd,
            context: gpu.context.clone(),
            winrt_device,
            _item: item,
            pool,
            session,
            frame,
            pool_w: size.Width,
            pool_h: size.Height,
            width,
            height,
            has_frame: false,
            ro_init,
        })
    }

    pub fn prepare_frame(&self) -> &ID3D11Texture2D {
        &self.frame
    }

    pub fn poll(&mut self, _timeout_ms: u32) -> Result<Poll> {
        if !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return Ok(Poll::Lost);
        }
        // Drain to the latest frame in the 2-frame pool so latency stays minimal.
        let mut latest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            latest = Some(f);
        }
        let Some(cap_frame) = latest else {
            return Ok(Poll::NoChange);
        };

        let content_size = cap_frame.ContentSize().unwrap_or_default();
        if content_size.Width > 0
            && content_size.Height > 0
            && (content_size.Width != self.pool_w || content_size.Height != self.pool_h)
        {
            let _ = self.pool.Recreate(
                &self.winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                content_size,
            );
            self.pool_w = content_size.Width;
            self.pool_h = content_size.Height;
        }

        if let Ok(surface) = cap_frame.Surface() {
            if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                if let Ok(src_tex) = unsafe { access.GetInterface::<ID3D11Texture2D>() } {
                    let mut src_desc = D3D11_TEXTURE2D_DESC::default();
                    unsafe { src_tex.GetDesc(&mut src_desc) };
                    let copy_w = src_desc.Width.min(self.width);
                    let copy_h = src_desc.Height.min(self.height);
                    let region = D3D11_BOX {
                        left: 0,
                        top: 0,
                        front: 0,
                        right: copy_w,
                        bottom: copy_h,
                        back: 1,
                    };
                    unsafe {
                        self.context.CopySubresourceRegion(&self.frame, 0, 0, 0, 0, &src_tex, 0, Some(&region));
                    }
                    self.has_frame = true;
                    let _ = cap_frame.Close();
                    return Ok(Poll::NewFrame);
                }
            }
        }
        let _ = cap_frame.Close();
        Ok(Poll::NoChange)
    }
}

impl Drop for WgcWindowCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        if self.ro_init {
            unsafe { RoUninitialize() };
        }
    }
}
