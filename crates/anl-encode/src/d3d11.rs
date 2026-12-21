//! Windows: the picture stays on the graphics card (D3D11 NV12 surfaces) all the way into
//! the hardware encoder. For the processor encoder the surfaces are read back one frame
//! late, so neither side ever waits for the other.

use crate::{base_context, drain_video, extradata, ffe, stamp_frame, EncoderChoice, VIDEO_TIME_BASE};
use anl_core::{Backend, EncodedPacket, Error, RateControl, Result, StreamParams};
use anl_ffmpeg_sys as ff;
use anl_gpu::GpuContext;
use std::ffi::{c_void, CString};
use std::ptr;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};

const BIND_RENDER_TARGET: u32 = 0x20;
const BIND_SHADER_RESOURCE: u32 = 0x8;

/// An NV12 GPU surface allocated from the encoder's D3D11 frame pool.
pub struct HwFrame {
    frame: *mut ff::AVFrame,
}

impl HwFrame {
    pub fn texture_ptr(&self) -> *mut c_void {
        unsafe { (*self.frame).data[0] as *mut c_void }
    }
    pub fn slice(&self) -> u32 {
        unsafe { (*self.frame).data[1] as usize as u32 }
    }
}

impl Drop for HwFrame {
    fn drop(&mut self) {
        unsafe { ff::av_frame_free(&mut self.frame) }
    }
}

/// Processor encoding: two CPU-readable copies of the picture, read one frame after they were made.
struct SoftwareInput {
    dctx: ID3D11DeviceContext,
    staging: [ID3D11Texture2D; 2],
    /// The copy still to be read: (index, time, keyframe wanted).
    pending: Option<(usize, i64, bool)>,
    next: usize,
    frame: *mut ff::AVFrame,
}

impl SoftwareInput {
    unsafe fn new(gpu: &GpuContext, width: u32, height: u32) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let make = || -> Result<ID3D11Texture2D> {
            let mut t: Option<ID3D11Texture2D> = None;
            gpu.device
                .CreateTexture2D(&desc, None, Some(&mut t))
                .map_err(|e| Error::Win(format!("CreateTexture2D(staging NV12): {e}")))?;
            t.ok_or_else(|| Error::msg("staging texture is null"))
        };
        let staging = [make()?, make()?];
        let mut frame = ff::av_frame_alloc();
        (*frame).format = ff::AV_PIX_FMT_YUV420P as _;
        (*frame).width = width as i32;
        (*frame).height = height as i32;
        let r = ff::av_frame_get_buffer(frame, 0);
        if r < 0 {
            ff::av_frame_free(&mut frame);
            return Err(ffe("av_frame_get_buffer(sw_frame)", r));
        }
        Ok(Self { dctx: gpu.context.clone(), staging, pending: None, next: 0, frame })
    }

    /// Reads copy `idx` (NV12) into the YUV 4:2:0 frame the encoder takes.
    unsafe fn read(&mut self, idx: usize, width: usize, height: usize) {
        let tex = &self.staging[idx];
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if self.dctx.Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_err() {
            return; // the previous picture is sent again
        }
        let _ = ff::av_frame_make_writable(self.frame);
        let f = &*self.frame;
        let src_y = mapped.pData as *const u8;
        let pitch = mapped.RowPitch as usize;
        for y in 0..height {
            ptr::copy_nonoverlapping(src_y.add(y * pitch), f.data[0].add(y * f.linesize[0] as usize), width);
        }
        let src_uv = src_y.add(height * pitch);
        for y in 0..height / 2 {
            let row = src_uv.add(y * pitch);
            let u = f.data[1].add(y * f.linesize[1] as usize);
            let v = f.data[2].add(y * f.linesize[2] as usize);
            for x in 0..width / 2 {
                *u.add(x) = *row.add(x * 2);
                *v.add(x) = *row.add(x * 2 + 1);
            }
        }
        self.dctx.Unmap(tex, 0);
    }
}

impl Drop for SoftwareInput {
    fn drop(&mut self) {
        unsafe { ff::av_frame_free(&mut self.frame) }
    }
}

pub struct VideoEncoder {
    ctx: *mut ff::AVCodecContext,
    hw_device: *mut ff::AVBufferRef,
    hw_frames: *mut ff::AVBufferRef,
    /// Only for `Backend::Software`.
    sw: Option<SoftwareInput>,
    pkt: *mut ff::AVPacket,
    pub choice: EncoderChoice,
    pub params: StreamParams,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

unsafe impl Send for VideoEncoder {}

impl VideoEncoder {
    pub fn new(
        gpu: &GpuContext,
        choice: EncoderChoice,
        width: u32,
        height: u32,
        fps: u32,
        rc: RateControl,
        force_short_gop: bool,
    ) -> Result<Self> {
        unsafe {
            let cname = CString::new(choice.name).unwrap();
            let codec = ff::avcodec_find_encoder_by_name(cname.as_ptr());
            if codec.is_null() {
                return Err(Error::Ffmpeg(format!("encoder {} not found in this FFmpeg build", choice.name)));
            }

            let mut hw_device = ff::av_hwdevice_ctx_alloc(ff::AV_HWDEVICE_TYPE_D3D11VA);
            if hw_device.is_null() {
                return Err(Error::msg("av_hwdevice_ctx_alloc failed"));
            }
            let dctx = (*hw_device).data as *mut ff::AVHWDeviceContext;
            let dhw = (*dctx).hwctx as *mut ff::AVD3D11VADeviceContext;
            (*dhw).device = gpu.device.clone().into_raw() as *mut _;
            (*dhw).device_context = gpu.context.clone().into_raw() as *mut _;
            let r = ff::av_hwdevice_ctx_init(hw_device);
            if r < 0 {
                ff::av_buffer_unref(&mut hw_device);
                return Err(ffe("av_hwdevice_ctx_init", r));
            }

            let mut hw_frames = ff::av_hwframe_ctx_alloc(hw_device);
            let fc = (*hw_frames).data as *mut ff::AVHWFramesContext;
            (*fc).format = ff::AV_PIX_FMT_D3D11 as _;
            (*fc).sw_format = ff::AV_PIX_FMT_NV12 as _;
            (*fc).width = width as i32;
            (*fc).height = height as i32;
            (*fc).initial_pool_size = 0; // textures are allocated as needed
            let fhw = (*fc).hwctx as *mut ff::AVD3D11VAFramesContext;
            (*fhw).BindFlags = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
            let r = ff::av_hwframe_ctx_init(hw_frames);
            if r < 0 {
                ff::av_buffer_unref(&mut hw_frames);
                ff::av_buffer_unref(&mut hw_device);
                return Err(ffe("av_hwframe_ctx_init", r));
            }

            let software = choice.backend == Backend::Software;
            let mut ctx = base_context(codec, choice, width, height, fps, rc, force_short_gop);
            if software {
                (*ctx).pix_fmt = ff::AV_PIX_FMT_YUV420P as _;
            } else {
                (*ctx).pix_fmt = ff::AV_PIX_FMT_D3D11 as _;
                (*ctx).hw_frames_ctx = ff::av_buffer_ref(hw_frames);
            }
            let r = ff::avcodec_open2(ctx, codec, ptr::null_mut());
            if r < 0 {
                ff::avcodec_free_context(&mut ctx);
                ff::av_buffer_unref(&mut hw_frames);
                ff::av_buffer_unref(&mut hw_device);
                return Err(ffe(&format!("avcodec_open2({})", choice.name), r));
            }

            let params = StreamParams {
                codec: choice.codec,
                width,
                height,
                fps,
                extradata: extradata(ctx),
                time_base: (1, VIDEO_TIME_BASE),
            };
            log::info!(
                "encoder {} opened: {}x{}@{} cq={} maxrate={}kbps gop={}",
                choice.name,
                width,
                height,
                fps,
                rc.cq,
                rc.maxrate_kbps,
                (*ctx).gop_size
            );
            let sw = if software {
                match SoftwareInput::new(gpu, width, height) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        ff::avcodec_free_context(&mut ctx);
                        ff::av_buffer_unref(&mut hw_frames);
                        ff::av_buffer_unref(&mut hw_device);
                        return Err(e);
                    }
                }
            } else {
                None
            };

            Ok(Self {
                ctx,
                hw_device,
                hw_frames,
                sw,
                pkt: ff::av_packet_alloc(),
                choice,
                params,
                width,
                height,
                fps,
            })
        }
    }

    pub fn alloc_frame(&mut self) -> Result<HwFrame> {
        unsafe {
            let mut f = ff::av_frame_alloc();
            let r = ff::av_hwframe_get_buffer(self.hw_frames, f, 0);
            if r < 0 {
                ff::av_frame_free(&mut f);
                return Err(ffe("av_hwframe_get_buffer", r));
            }
            Ok(HwFrame { frame: f })
        }
    }

    /// Submit a converted NV12 frame with timestamp `pts_90k` (in 1/90000 s units).
    pub fn encode(
        &mut self,
        frame: &HwFrame,
        pts_90k: i64,
        force_keyframe: bool,
        sink: &mut dyn FnMut(EncodedPacket),
    ) -> Result<()> {
        unsafe {
            if self.sw.is_some() {
                let (w, h) = (self.width as usize, self.height as usize);
                let sw = self.sw.as_mut().unwrap();
                let idx = sw.next;
                let raw = frame.texture_ptr();
                if let Some(src) = anl_gpu::borrow_texture(&raw) {
                    sw.dctx.CopySubresourceRegion(&sw.staging[idx], 0, 0, 0, 0, src, frame.slice(), None);
                }
                sw.next ^= 1;
                let earlier = sw.pending.replace((idx, pts_90k, force_keyframe));
                return match earlier {
                    Some(p) => self.send_software(p, w, h, sink),
                    None => Ok(()),
                };
            }

            stamp_frame(frame.frame, pts_90k, force_keyframe);
            let r = ff::avcodec_send_frame(self.ctx, frame.frame);
            if r < 0 && r != ff::AVERROR_EAGAIN {
                return Err(ffe("avcodec_send_frame", r));
            }
            drain_video(self.ctx, self.pkt, self.fps, sink)
        }
    }

    unsafe fn send_software(
        &mut self,
        (idx, pts, key): (usize, i64, bool),
        w: usize,
        h: usize,
        sink: &mut dyn FnMut(EncodedPacket),
    ) -> Result<()> {
        let sw = self.sw.as_mut().unwrap();
        sw.read(idx, w, h);
        stamp_frame(sw.frame, pts, key);
        let r = ff::avcodec_send_frame(self.ctx, sw.frame);
        if r < 0 && r != ff::AVERROR_EAGAIN {
            return Err(ffe("avcodec_send_frame(sw)", r));
        }
        drain_video(self.ctx, self.pkt, self.fps, sink)
    }

    pub fn flush(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        unsafe {
            if let Some(p) = self.sw.as_mut().and_then(|s| s.pending.take()) {
                let (w, h) = (self.width as usize, self.height as usize);
                self.send_software(p, w, h, sink)?;
            }
            let r = ff::avcodec_send_frame(self.ctx, ptr::null());
            if r < 0 && r != ff::AVERROR_EOF_CODE {
                return Err(ffe("flush send_frame", r));
            }
            drain_video(self.ctx, self.pkt, self.fps, sink)
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            self.sw = None;
            ff::av_packet_free(&mut self.pkt);
            ff::avcodec_free_context(&mut self.ctx);
            ff::av_buffer_unref(&mut self.hw_frames);
            ff::av_buffer_unref(&mut self.hw_device);
        }
    }
}
