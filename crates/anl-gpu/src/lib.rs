//! D3D11 device management, GPU-side BGRA → NV12 conversion (with zero-copy
//! region cropping & bounded view cache), and pure-GPU alpha-blended cursor
//! overlay (ZERO `IDXGISurface1::GetDC` readbacks or pipeline stalls!).

use anl_core::{Error, Result};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HCURSOR, ICONINFO,
};

pub fn win_err(ctx: &str, e: windows::core::Error) -> Error {
    Error::Win(format!("{ctx}: {e}"))
}

#[derive(Debug, Clone, Copy)]
pub struct CropRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone)]
pub struct OutputInfo {
    pub adapter_index: u32,
    pub output_index: u32,
    pub adapter_name: String,
    pub vendor_id: u32,
    pub device_name: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub dedicated_vram_mb: u64,
}

fn wstr(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

pub fn enumerate_outputs() -> Result<Vec<OutputInfo>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| win_err("CreateDXGIFactory1", e))?;
        let mut list = Vec::new();
        let mut ai = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            let desc = adapter.GetDesc1().map_err(|e| win_err("GetDesc1", e))?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                let mut oi = 0u32;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    if let Ok(od) = output.GetDesc() {
                        if od.AttachedToDesktop.as_bool() {
                            let r = od.DesktopCoordinates;
                            list.push(OutputInfo {
                                adapter_index: ai,
                                output_index: oi,
                                adapter_name: wstr(&desc.Description),
                                vendor_id: desc.VendorId,
                                device_name: wstr(&od.DeviceName),
                                left: r.left,
                                top: r.top,
                                width: (r.right - r.left) as u32,
                                height: (r.bottom - r.top) as u32,
                                dedicated_vram_mb: (desc.DedicatedVideoMemory / (1024 * 1024)) as u64,
                            });
                        }
                    }
                    oi += 1;
                }
            }
            ai += 1;
        }
        Ok(list)
    }
}

pub fn enumerate_adapters() -> Result<Vec<(u32, String, u32)>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| win_err("CreateDXGIFactory1", e))?;
        let mut v = Vec::new();
        let mut i = 0;
        while let Ok(a) = factory.EnumAdapters1(i) {
            let d = a.GetDesc1().map_err(|e| win_err("GetDesc1", e))?;
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                v.push((i, wstr(&d.Description), d.VendorId));
            }
            i += 1;
        }
        Ok(v)
    }
}

#[derive(Clone)]
pub struct GpuContext {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub adapter: IDXGIAdapter1,
    pub vendor_id: u32,
    pub adapter_name: String,
}

impl GpuContext {
    pub fn new(adapter_index: u32) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| win_err("CreateDXGIFactory1", e))?;
            let adapter = factory
                .EnumAdapters1(adapter_index)
                .map_err(|e| win_err("EnumAdapters1", e))?;
            let desc = adapter.GetDesc1().map_err(|e| win_err("GetDesc1", e))?;
            let base: IDXGIAdapter = adapter.cast().map_err(|e| win_err("cast adapter", e))?;

            let levels: [D3D_FEATURE_LEVEL; 2] = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                &base,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| win_err("D3D11CreateDevice", e))?;
            let device = device.ok_or_else(|| Error::msg("no D3D11 device"))?;
            let context = context.ok_or_else(|| Error::msg("no D3D11 context"))?;

            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            Ok(Self {
                device,
                context,
                adapter,
                vendor_id: desc.VendorId,
                adapter_name: wstr(&desc.Description),
            })
        }
    }

    pub fn output1(&self, output_index: u32) -> Result<IDXGIOutput1> {
        unsafe {
            let out = self
                .adapter
                .EnumOutputs(output_index)
                .map_err(|e| win_err("EnumOutputs", e))?;
            out.cast::<IDXGIOutput1>().map_err(|e| win_err("IDXGIOutput1", e))
        }
    }

    pub fn create_bgra_texture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .map_err(|e| win_err("CreateTexture2D", e))?;
            tex.ok_or_else(|| Error::msg("texture creation returned null"))
        }
    }
}

// ─────────────────────────── Zero-Copy GPU Cursor Overlay ───────────────────────────

const CURSOR_SZ: u32 = 64;

const CURSOR_HLSL: &str = r#"
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
VSOut vs_main(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return o;
}
Texture2D<float4> tex : register(t0);
SamplerState smp : register(s0);
float4 ps_main(VSOut i) : SV_TARGET {
    return tex.Sample(smp, i.uv);
}
"#;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorSnapshot {
    pub visible: bool,
    pub hcursor: isize,
    pub x: i32,
    pub y: i32,
}

/// Pure-GPU alpha-blended cursor renderer:
/// - Caches the 64×64 cursor sprite in VRAM and ONLY re-uploads 16 KB when `HCURSOR` changes.
/// - Renders the cursor directly onto the destination BGRA texture via a 4-vertex quad (~0.005 ms).
/// - ZERO `IDXGISurface1::GetDC`, ZERO full-frame CPU readback, ZERO GPU pipeline stalls!
pub struct GpuCursorOverlay {
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    cursor_tex: ID3D11Texture2D,
    cursor_srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
    cached_hcursor: isize,
    hot_x: i32,
    hot_y: i32,
    rgba_scratch: Vec<u8>,
}

impl GpuCursorOverlay {
    pub fn new(gpu: &GpuContext, target_bgra: &ID3D11Texture2D) -> Result<Self> {
        unsafe {
            let vs_blob = compile_hlsl(CURSOR_HLSL, "vs_main\0", "vs_5_0\0")?;
            let ps_blob = compile_hlsl(CURSOR_HLSL, "ps_main\0", "ps_5_0\0")?;
            let vs_bytes = std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize());
            let ps_bytes = std::slice::from_raw_parts(ps_blob.GetBufferPointer() as *const u8, ps_blob.GetBufferSize());

            let mut vs: Option<ID3D11VertexShader> = None;
            gpu.device
                .CreateVertexShader(vs_bytes, None, Some(&mut vs))
                .map_err(|e| win_err("CreateVertexShader", e))?;
            let mut ps: Option<ID3D11PixelShader> = None;
            gpu.device
                .CreatePixelShader(ps_bytes, None, Some(&mut ps))
                .map_err(|e| win_err("CreatePixelShader", e))?;

            let smp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            gpu.device
                .CreateSamplerState(&smp_desc, Some(&mut sampler))
                .map_err(|e| win_err("CreateSamplerState", e))?;

            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend: Option<ID3D11BlendState> = None;
            gpu.device
                .CreateBlendState(&blend_desc, Some(&mut blend))
                .map_err(|e| win_err("CreateBlendState", e))?;

            let ctex_desc = D3D11_TEXTURE2D_DESC {
                Width: CURSOR_SZ,
                Height: CURSOR_SZ,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut cursor_tex: Option<ID3D11Texture2D> = None;
            gpu.device
                .CreateTexture2D(&ctex_desc, None, Some(&mut cursor_tex))
                .map_err(|e| win_err("CreateTexture2D(cursor)", e))?;
            let cursor_tex = cursor_tex.ok_or_else(|| Error::msg("null cursor_tex"))?;

            let mut cursor_srv: Option<ID3D11ShaderResourceView> = None;
            gpu.device
                .CreateShaderResourceView(&cursor_tex, None, Some(&mut cursor_srv))
                .map_err(|e| win_err("CreateShaderResourceView(cursor)", e))?;

            let mut rtv: Option<ID3D11RenderTargetView> = None;
            gpu.device
                .CreateRenderTargetView(target_bgra, None, Some(&mut rtv))
                .map_err(|e| win_err("CreateRenderTargetView(target)", e))?;

            Ok(Self {
                context: gpu.context.clone(),
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                sampler: sampler.unwrap(),
                blend: blend.unwrap(),
                cursor_tex,
                cursor_srv: cursor_srv.unwrap(),
                rtv: rtv.unwrap(),
                cached_hcursor: 0,
                hot_x: 0,
                hot_y: 0,
                rgba_scratch: vec![0u8; (CURSOR_SZ * CURSOR_SZ * 4) as usize],
            })
        }
    }

    /// Query lightweight Win32 cursor state (~1 µs, zero GDI allocation).
    pub fn query_cursor(origin_x: i32, origin_y: i32, w: u32, h: u32) -> CursorSnapshot {
        unsafe {
            let mut ci = CURSORINFO {
                cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut ci).is_err() || (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.is_invalid() {
                return CursorSnapshot::default();
            }
            let x = ci.ptScreenPos.x - origin_x;
            let y = ci.ptScreenPos.y - origin_y;
            let inside = x >= -64 && y >= -64 && x < w as i32 + 64 && y < h as i32 + 64;
            CursorSnapshot {
                visible: inside,
                hcursor: ci.hCursor.0 as isize,
                x,
                y,
            }
        }
    }

    /// Render the cached GPU cursor sprite onto `self.rtv` at `snap`.
    pub fn draw(&mut self, snap: CursorSnapshot) {
        if !snap.visible || snap.hcursor == 0 {
            return;
        }
        if snap.hcursor != self.cached_hcursor {
            self.upload_cursor_shape(HCURSOR(snap.hcursor as *mut _));
            self.cached_hcursor = snap.hcursor;
        }
        let left = (snap.x - self.hot_x) as f32;
        let top = (snap.y - self.hot_y) as f32;
        let vp = D3D11_VIEWPORT {
            TopLeftX: left,
            TopLeftY: top,
            Width: CURSOR_SZ as f32,
            Height: CURSOR_SZ as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            self.context.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
            self.context.OMSetBlendState(&self.blend, None, 0xFFFF_FFFF);
            self.context.RSSetViewports(Some(&[vp]));
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.context.IASetInputLayout(None);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(&self.ps, None);
            self.context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.context.PSSetShaderResources(0, Some(&[Some(self.cursor_srv.clone())]));
            self.context.Draw(4, 0);
            // Unbind SRV/RTV so VideoProcessor can read target cleanly without hazard warnings.
            self.context.OMSetRenderTargets(Some(&[None]), None);
            self.context.PSSetShaderResources(0, Some(&[None]));
        }
    }

    fn upload_cursor_shape(&mut self, hcursor: HCURSOR) {
        unsafe {
            let mut ii = ICONINFO::default();
            self.hot_x = 0;
            self.hot_y = 0;
            if GetIconInfo(hcursor.into(), &mut ii).is_ok() {
                self.hot_x = ii.xHotspot as i32;
                self.hot_y = ii.yHotspot as i32;
                if !ii.hbmMask.is_invalid() {
                    let _ = DeleteObject(ii.hbmMask.into());
                }
                if !ii.hbmColor.is_invalid() {
                    let _ = DeleteObject(ii.hbmColor.into());
                }
            }

            // Rasterize the cursor icon once onto a tiny 64×64 DIBSection (16 KB).
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: CURSOR_SZ as i32,
                    biHeight: -(CURSOR_SZ as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            if let Ok(dib) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                if !bits.is_null() {
                    let old = SelectObject(dc, dib.into());
                    // Render onto transparent black; also detect monochrome cursors whose alpha=0.
                    std::ptr::write_bytes(bits as *mut u8, 0, self.rgba_scratch.len());
                    let _ = DrawIconEx(dc, 0, 0, hcursor.into(), 0, 0, 0, None, DI_NORMAL);
                    let src = std::slice::from_raw_parts(bits as *const u8, self.rgba_scratch.len());
                    let has_alpha = src.chunks_exact(4).any(|px| px[3] != 0);
                    if has_alpha {
                        self.rgba_scratch.copy_from_slice(src);
                    } else {
                        // Monochrome / I-beam cursor: draw on white vs black to synthesize crisp alpha!
                        let mut on_black = vec![0u8; self.rgba_scratch.len()];
                        on_black.copy_from_slice(src);
                        std::ptr::write_bytes(bits as *mut u8, 0xFF, self.rgba_scratch.len());
                        let _ = DrawIconEx(dc, 0, 0, hcursor.into(), 0, 0, 0, None, DI_NORMAL);
                        let on_white = std::slice::from_raw_parts(bits as *const u8, self.rgba_scratch.len());
                        for i in (0..self.rgba_scratch.len()).step_by(4) {
                            let same = on_black[i] == on_white[i]
                                && on_black[i + 1] == on_white[i + 1]
                                && on_black[i + 2] == on_white[i + 2];
                            if same {
                                self.rgba_scratch[i] = on_black[i];
                                self.rgba_scratch[i + 1] = on_black[i + 1];
                                self.rgba_scratch[i + 2] = on_black[i + 2];
                                self.rgba_scratch[i + 3] = 255;
                            } else if on_black[i] != 0 || on_white[i] != 255 {
                                // XOR cursor (e.g. text I-beam): make clearly visible crisp white/gray.
                                self.rgba_scratch[i] = 235;
                                self.rgba_scratch[i + 1] = 235;
                                self.rgba_scratch[i + 2] = 235;
                                self.rgba_scratch[i + 3] = 230;
                            } else {
                                self.rgba_scratch[i..i + 4].fill(0);
                            }
                        }
                    }
                    self.context.UpdateSubresource(
                        &self.cursor_tex,
                        0,
                        None,
                        self.rgba_scratch.as_ptr() as *const c_void,
                        CURSOR_SZ * 4,
                        0,
                    );
                    SelectObject(dc, old);
                }
                let _ = DeleteObject(dib.into());
            }
            let _ = DeleteDC(dc);
        }
    }
}

unsafe fn compile_hlsl(src: &str, entry: &str, target: &str) -> Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    D3DCompile(
        src.as_ptr() as *const c_void,
        src.len(),
        PCSTR::null(),
        None,
        None,
        PCSTR(entry.as_ptr()),
        PCSTR(target.as_ptr()),
        0,
        0,
        &mut code,
        Some(&mut err),
    )
    .map_err(|e| win_err("D3DCompile(cursor)", e))?;
    code.ok_or_else(|| Error::msg("D3DCompile returned empty blob"))
}

// ─────────────────────────── GPU BGRA → NV12 Converter ───────────────────────────

/// Largest centred rectangle with the source's shape (black bars fill the rest).
fn fit_rect(src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> RECT {
    let scale = (out_w as f64 / src_w.max(1) as f64).min(out_h as f64 / src_h.max(1) as f64);
    let fit = |src: u32, out: u32| {
        let n = ((src as f64 * scale).round() as u32).clamp(2, out);
        // Within a couple of pixels of the full size: no hairline bars.
        if out - n <= 2 { out } else { n & !1 }
    };
    let (w, h) = (fit(src_w, out_w), fit(src_h, out_h));
    let (x, y) = ((((out_w - w) / 2) & !1) as i32, (((out_h - h) / 2) & !1) as i32);
    RECT { left: x, top: y, right: x + w as i32, bottom: y + h as i32 }
}

/// BGRA → NV12 (BT.709, limited range) + optional zero-copy crop/scale on the
/// GPU's fixed-function video hardware (`ID3D11VideoProcessor`), plus static-frame
/// NV12 GPU cache so unchanged frames skip `VideoProcessorBlt` completely!
pub struct Nv12Converter {
    context: ID3D11DeviceContext,
    video_ctx: ID3D11VideoContext,
    video_dev: ID3D11VideoDevice,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    in_view: Option<(usize, ID3D11VideoProcessorInputView)>,
    out_views: HashMap<(usize, u32), ID3D11VideoProcessorOutputView>,
    /// Single GPU-resident NV12 copy of the last converted frame for zero-shader static reuse.
    cached_nv12: Option<ID3D11Texture2D>,
    cached_valid: bool,
}

impl Nv12Converter {
    pub fn new(
        gpu: &GpuContext,
        in_w: u32,
        in_h: u32,
        out_w: u32,
        out_h: u32,
        fps: u32,
        crop: Option<CropRect>,
    ) -> Result<Self> {
        unsafe {
            let video_dev: ID3D11VideoDevice = gpu.device.cast().map_err(|e| win_err("ID3D11VideoDevice", e))?;
            let video_ctx: ID3D11VideoContext = gpu.context.cast().map_err(|e| win_err("ID3D11VideoContext", e))?;

            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
                InputWidth: in_w,
                InputHeight: in_h,
                OutputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
                OutputWidth: out_w,
                OutputHeight: out_h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let enumerator = video_dev
                .CreateVideoProcessorEnumerator(&content)
                .map_err(|e| win_err("CreateVideoProcessorEnumerator", e))?;
            let processor = video_dev
                .CreateVideoProcessor(&enumerator, 0)
                .map_err(|e| win_err("CreateVideoProcessor", e))?;

            let cs_in = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (2 << 4) };
            let cs_out = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) };
            video_ctx.VideoProcessorSetStreamColorSpace(&processor, 0, &cs_in);
            video_ctx.VideoProcessorSetOutputColorSpace(&processor, &cs_out);
            video_ctx.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            video_ctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

            let src = match crop {
                Some(c) => RECT {
                    left: c.left.clamp(0, in_w as i32 - 2),
                    top: c.top.clamp(0, in_h as i32 - 2),
                    right: c.right.clamp(2, in_w as i32),
                    bottom: c.bottom.clamp(2, in_h as i32),
                },
                None => RECT { left: 0, top: 0, right: in_w as i32, bottom: in_h as i32 },
            };
            let full = RECT { left: 0, top: 0, right: out_w as i32, bottom: out_h as i32 };
            let dst = fit_rect((src.right - src.left) as u32, (src.bottom - src.top) as u32, out_w, out_h);
            video_ctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src));
            video_ctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst));
            video_ctx.VideoProcessorSetOutputTargetRect(&processor, true, Some(&full));

            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut cached_nv12: Option<ID3D11Texture2D> = None;
            let _ = gpu.device.CreateTexture2D(&nv12_desc, None, Some(&mut cached_nv12));

            Ok(Self {
                context: gpu.context.clone(),
                video_ctx,
                video_dev,
                enumerator,
                processor,
                in_view: None,
                out_views: HashMap::new(),
                cached_nv12,
                cached_valid: false,
            })
        }
    }

    fn input_view(&mut self, src: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorInputView> {
        let key = src.as_raw() as usize;
        if let Some((k, v)) = &self.in_view {
            if *k == key {
                return Ok(v.clone());
            }
        }
        unsafe {
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 },
                },
            };
            let mut view: Option<ID3D11VideoProcessorInputView> = None;
            self.video_dev
                .CreateVideoProcessorInputView(src, &self.enumerator, &desc, Some(&mut view))
                .map_err(|e| win_err("CreateVideoProcessorInputView", e))?;
            let view = view.ok_or_else(|| Error::msg("null input view"))?;
            self.in_view = Some((key, view.clone()));
            Ok(view)
        }
    }

    fn output_view(&mut self, dst: &ID3D11Texture2D, slice: u32) -> Result<ID3D11VideoProcessorOutputView> {
        let key = (dst.as_raw() as usize, slice);
        if let Some(v) = self.out_views.get(&key) {
            return Ok(v.clone());
        }
        // Strictly bound cached views so COM never pins stale textures in VRAM/RAM!
        if self.out_views.len() >= 10 {
            self.out_views.clear();
        }
        unsafe {
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2DArray: D3D11_TEX2D_ARRAY_VPOV { MipSlice: 0, FirstArraySlice: slice, ArraySize: 1 },
                },
            };
            let mut view: Option<ID3D11VideoProcessorOutputView> = None;
            self.video_dev
                .CreateVideoProcessorOutputView(dst, &self.enumerator, &desc, Some(&mut view))
                .map_err(|e| win_err("CreateVideoProcessorOutputView", e))?;
            let view = view.ok_or_else(|| Error::msg("null output view"))?;
            self.out_views.insert(key, view.clone());
            Ok(view)
        }
    }

    /// Convert `src` (BGRA) into `dst` (NV12). When `src_changed == false` and a
    /// previous NV12 frame is cached in VRAM, copies directly via GPU DMA without
    /// running `VideoProcessorBlt` shaders (near-0% GPU 3D load on static frames!).
    pub fn convert(&mut self, src: &ID3D11Texture2D, dst: &ID3D11Texture2D, dst_slice: u32, src_changed: bool) -> Result<()> {
        if !src_changed && self.cached_valid {
            if let Some(ref cached) = self.cached_nv12 {
                unsafe {
                    self.context.CopySubresourceRegion(dst, dst_slice, 0, 0, 0, cached, 0, None);
                }
                return Ok(());
            }
        }
        let in_view = self.input_view(src)?;
        let out_view = self.output_view(dst, dst_slice)?;
        unsafe {
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(in_view)),
                ..Default::default()
            };
            let streams = [stream];
            let r = self.video_ctx.VideoProcessorBlt(&self.processor, &out_view, 0, &streams);
            for s in streams {
                ManuallyDrop::into_inner(s.pInputSurface);
            }
            r.map_err(|e| win_err("VideoProcessorBlt", e))?;
            if let Some(ref cached) = self.cached_nv12 {
                if !src_changed {
                    self.context.CopySubresourceRegion(cached, 0, 0, 0, 0, dst, dst_slice, None);
                    self.cached_valid = true;
                } else {
                    // During rapid 120 FPS motion, skip extra cache copy; mark invalid so next static tick populates it once.
                    self.cached_valid = false;
                }
            }
            Ok(())
        }
    }
}

/// # Safety
/// `ptr` must be a valid `ID3D11Texture2D*` that outlives the returned reference.
pub unsafe fn borrow_texture<'a>(ptr: &'a *mut c_void) -> Option<&'a ID3D11Texture2D> {
    ID3D11Texture2D::from_raw_borrowed(ptr)
}

#[cfg(test)]
mod tests {
    use super::fit_rect;

    #[test]
    fn fit_keeps_shape_and_centres() {
        let f = |a, b, c, d| {
            let r = fit_rect(a, b, c, d);
            (r.left, r.top, r.right, r.bottom)
        };
        assert_eq!(f(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(f(1280, 720, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(f(1440, 1080, 1920, 1080), (240, 0, 1680, 1080));
        assert_eq!(f(1920, 1200, 1920, 1080), (96, 0, 1824, 1080));
    }
}
