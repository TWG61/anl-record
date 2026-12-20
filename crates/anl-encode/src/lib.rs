//! Hardware video encoding (NVENC / AMF / QSV with D3D11 zero-copy frames)
//! and Opus audio encoding (`libopus`) through FFmpeg (libav).

use anl_core::{
    AudioStreamParams, Backend, Codec, EncodedPacket, Error, RateControl, Result, StreamKind, StreamParams,
};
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
/// Video clock base: 90,000 Hz divides 24/25/30/50/60/120/144/240 FPS cleanly.
pub const VIDEO_TIME_BASE: i32 = 90_000;
/// Opus audio sample rate and frame size (20 ms exact).
pub const OPUS_SAMPLE_RATE: u32 = 48_000;
pub const OPUS_FRAME_SAMPLES: usize = 960;

/// A (codec, backend) pair that opened successfully on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderChoice {
    pub codec: Codec,
    pub backend: Backend,
    pub name: &'static str,
}

pub fn encoder_name(codec: Codec, backend: Backend) -> &'static str {
    match (codec, backend) {
        (Codec::Av1, Backend::Nvenc) => "av1_nvenc",
        (Codec::Hevc, Backend::Nvenc) => "hevc_nvenc",
        (Codec::H264, Backend::Nvenc) => "h264_nvenc",
        (Codec::Av1, Backend::Amf) => "av1_amf",
        (Codec::Hevc, Backend::Amf) => "hevc_amf",
        (Codec::H264, Backend::Amf) => "h264_amf",
        (Codec::Av1, Backend::Qsv) => "av1_qsv",
        (Codec::Hevc, Backend::Qsv) => "hevc_qsv",
        (Codec::H264, Backend::Qsv) => "h264_qsv",
        (_, Backend::Software) => "libopenh264",
    }
}

fn ffe(ctx: &str, code: i32) -> Error {
    Error::Ffmpeg(format!("{ctx}: {} ({code})", ff::err_string(code)))
}

unsafe fn set_opt(obj: *mut c_void, key: &str, val: &str) -> bool {
    let (k, v) = (CString::new(key).unwrap(), CString::new(val).unwrap());
    let r = ff::av_opt_set(obj, k.as_ptr(), v.as_ptr(), 0);
    if r < 0 {
        log::debug!("encoder option {key}={val} skipped: {}", ff::err_string(r));
    }
    r >= 0
}

/// Probe hardware encoders for a single GPU vendor backend only (avoids loading unused vendor DLLs into RAM).
pub fn probe_backend(backend: Backend) -> Vec<EncoderChoice> {
    if backend == Backend::Software {
        return if probe_one("libopenh264") {
            vec![EncoderChoice { codec: Codec::H264, backend: Backend::Software, name: "libopenh264" }]
        } else {
            Vec::new()
        };
    }
    let mut found = Vec::new();
    for codec in Codec::PREFERENCE {
        let name = encoder_name(codec, backend);
        if probe_one(name) {
            found.push(EncoderChoice { codec, backend, name });
        }
    }
    found
}

/// Probe every (codec, backend) hardware encoder across all vendors.
pub fn probe_all() -> Vec<EncoderChoice> {
    let mut found = Vec::new();
    for backend in [Backend::Nvenc, Backend::Amf, Backend::Qsv] {
        found.extend(probe_backend(backend));
    }
    found
}

fn probe_one(name: &str) -> bool {
    unsafe {
        ff::av_log_set_level(ff::AV_LOG_QUIET as i32);
        let cname = CString::new(name).unwrap();
        let enc = ff::avcodec_find_encoder_by_name(cname.as_ptr());
        if enc.is_null() {
            return false;
        }
        let mut ctx = ff::avcodec_alloc_context3(enc);
        if ctx.is_null() {
            return false;
        }
        (*ctx).width = 1280;
        (*ctx).height = 720;
        (*ctx).time_base = ff::rational(1, 60);
        (*ctx).framerate = ff::rational(60, 1);
        (*ctx).pix_fmt = if name == "libopenh264" {
            ff::AV_PIX_FMT_YUV420P as _
        } else {
            ff::AV_PIX_FMT_NV12 as _
        };
        let ok = ff::avcodec_open2(ctx, enc, ptr::null_mut()) >= 0;
        ff::avcodec_free_context(&mut ctx);
        ff::av_log_set_level(ff::AV_LOG_WARNING as i32);
        ok
    }
}

/// Pick the best zero-copy hardware encoder for the GPU with `vendor_id`.
/// Only falls back to `libopenh264` CPU encoding on PCs/VMs with ZERO usable hardware encoders.
pub fn select_encoder(available: &[EncoderChoice], vendor_id: u32, preferred: Option<Codec>) -> Result<EncoderChoice> {
    if let Some(backend) = Backend::from_vendor_id(vendor_id) {
        let mine: Vec<_> = available.iter().filter(|e| e.backend == backend).copied().collect();
        if let Some(p) = preferred {
            if let Some(e) = mine.iter().find(|e| e.codec == p) {
                return Ok(*e);
            }
            if !mine.is_empty() {
                log::warn!("requested codec {} unavailable on {}, falling back", p.label(), backend.label());
            }
        }
        for c in Codec::PREFERENCE {
            if let Some(e) = mine.iter().find(|e| e.codec == c) {
                return Ok(*e);
            }
        }
    }
    // Universal last-resort fallback for old GPUs / VMs without NVENC, AMF, or QSV.
    if probe_one("libopenh264") {
        log::warn!("no hardware encoder available for vendor 0x{vendor_id:04X}; using universal libopenh264 fallback");
        return Ok(EncoderChoice {
            codec: Codec::H264,
            backend: Backend::Software,
            name: "libopenh264",
        });
    }
    Err(Error::NoEncoder)
}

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

pub struct VideoEncoder {
    ctx: *mut ff::AVCodecContext,
    hw_device: *mut ff::AVBufferRef,
    hw_frames: *mut ff::AVBufferRef,
    /// Only allocated for `Backend::Software` (old PCs/VMs with zero hardware encoders).
    sw_staging: Option<(ID3D11DeviceContext, ID3D11Texture2D)>,
    sw_frame: *mut ff::AVFrame,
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
            (*fc).initial_pool_size = 0; // dynamic individual textures (compatible with B-frames + lookahead)
            let fhw = (*fc).hwctx as *mut ff::AVD3D11VAFramesContext;
            (*fhw).BindFlags = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
            let r = ff::av_hwframe_ctx_init(hw_frames);
            if r < 0 {
                ff::av_buffer_unref(&mut hw_frames);
                ff::av_buffer_unref(&mut hw_device);
                return Err(ffe("av_hwframe_ctx_init", r));
            }

            // Try with full compression (B-frames + lookahead); fall back to 0 B-frames if driver rejects it.
            let ctx = match Self::open_ctx(codec, hw_frames, choice, width, height, fps, rc, force_short_gop, true) {
                Ok(c) => c,
                Err(first_err) => {
                    log::warn!("encoder {} failed with B-frames ({first_err}); retrying without B-frames", choice.name);
                    match Self::open_ctx(codec, hw_frames, choice, width, height, fps, rc, force_short_gop, false) {
                        Ok(c) => c,
                        Err(e) => {
                            ff::av_buffer_unref(&mut hw_frames);
                            ff::av_buffer_unref(&mut hw_device);
                            return Err(e);
                        }
                    }
                }
            };

            let extradata = if (*ctx).extradata.is_null() || (*ctx).extradata_size <= 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*ctx).extradata, (*ctx).extradata_size as usize).to_vec()
            };
            let params = StreamParams {
                codec: choice.codec,
                width,
                height,
                fps,
                extradata,
                time_base: (1, VIDEO_TIME_BASE),
            };
            log::info!(
                "encoder {} opened: {}x{}@{} cq={} maxrate={}kbps bf={} gop={}",
                choice.name,
                width,
                height,
                fps,
                rc.cq,
                rc.maxrate_kbps,
                (*ctx).max_b_frames,
                (*ctx).gop_size
            );
            let (sw_staging, sw_frame) = if choice.backend == Backend::Software {
                let sdesc = D3D11_TEXTURE2D_DESC {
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
                let mut stex: Option<ID3D11Texture2D> = None;
                gpu.device
                    .CreateTexture2D(&sdesc, None, Some(&mut stex))
                    .map_err(|e| Error::Win(format!("CreateTexture2D(staging NV12): {e}")))?;
                let mut sf = ff::av_frame_alloc();
                (*sf).format = ff::AV_PIX_FMT_YUV420P as _;
                (*sf).width = width as i32;
                (*sf).height = height as i32;
                let r = ff::av_frame_get_buffer(sf, 0);
                if r < 0 {
                    ff::av_frame_free(&mut sf);
                    ff::avcodec_free_context(&mut (ctx as *mut _));
                    ff::av_buffer_unref(&mut hw_frames);
                    ff::av_buffer_unref(&mut hw_device);
                    return Err(ffe("av_frame_get_buffer(sw_frame)", r));
                }
                (Some((gpu.context.clone(), stex.unwrap())), sf)
            } else {
                (None, ptr::null_mut())
            };

            Ok(Self {
                ctx,
                hw_device,
                hw_frames,
                sw_staging,
                sw_frame,
                pkt: ff::av_packet_alloc(),
                choice,
                params,
                width,
                height,
                fps,
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn open_ctx(
        codec: *const ff::AVCodec,
        hw_frames: *mut ff::AVBufferRef,
        choice: EncoderChoice,
        width: u32,
        height: u32,
        fps: u32,
        rc: RateControl,
        force_short_gop: bool,
        allow_bframes: bool,
    ) -> Result<*mut ff::AVCodecContext> {
        let mut ctx = ff::avcodec_alloc_context3(codec);
        let gop_secs = if force_short_gop { rc.gop_secs.min(2) } else { rc.gop_secs };
        (*ctx).width = width as i32;
        (*ctx).height = height as i32;
        (*ctx).time_base = ff::rational(1, VIDEO_TIME_BASE);
        (*ctx).framerate = ff::rational(fps as i32, 1);
        if choice.backend == Backend::Software {
            (*ctx).pix_fmt = ff::AV_PIX_FMT_YUV420P as _;
        } else {
            (*ctx).pix_fmt = ff::AV_PIX_FMT_D3D11 as _;
            (*ctx).hw_frames_ctx = ff::av_buffer_ref(hw_frames);
        }
        (*ctx).gop_size = (fps * gop_secs.max(1)) as i32;
        (*ctx).max_b_frames = 0;
        (*ctx).color_range = ff::AVCOL_RANGE_MPEG as _;
        (*ctx).colorspace = ff::AVCOL_SPC_BT709 as _;
        (*ctx).color_primaries = ff::AVCOL_PRI_BT709 as _;
        (*ctx).color_trc = ff::AVCOL_TRC_BT709 as _;
        (*ctx).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;

        Self::configure(ctx, choice, fps, rc, allow_bframes);

        let r = ff::avcodec_open2(ctx, codec, ptr::null_mut());
        if r < 0 {
            ff::avcodec_free_context(&mut ctx);
            return Err(ffe(&format!("avcodec_open2({})", choice.name), r));
        }
        Ok(ctx)
    }

    unsafe fn configure(
        ctx: *mut ff::AVCodecContext,
        choice: EncoderChoice,
        fps: u32,
        rc: RateControl,
        allow_bframes: bool,
    ) {
        let p = (*ctx).priv_data;
        let maxrate = rc.maxrate_kbps as i64 * 1000;
        let high_fps = fps > 60;
        match choice.backend {
            Backend::Nvenc => {
                // Dedicated NVENC ASIC encoding with zero CUDA 3D/lookahead/AQ stalls.
                // Above 60 FPS (e.g. 120 FPS): switch to fast p1-p3 + tune=ll + 0 B-frames so
                // NVENC easily keeps up at 120 FPS without hammering GPU 3D or stuttering.
                let preset = if high_fps {
                    match rc.quality_tier {
                        0 | 1 => "p1",
                        _ => "p2",
                    }
                } else {
                    match rc.quality_tier {
                        0 => "p3",
                        1 => "p4",
                        _ => "p5",
                    }
                };
                set_opt(p, "preset", preset);
                set_opt(p, "tune", if high_fps { "ll" } else { "hq" });
                set_opt(p, "rc", "vbr");
                set_opt(p, "cq", &rc.cq.to_string());
                set_opt(p, "spatial-aq", "0");
                set_opt(p, "temporal-aq", "0");
                set_opt(p, "forced-idr", "1");
                set_opt(p, "multipass", "disabled");
                if high_fps {
                    set_opt(p, "zerolatency", "1");
                    (*ctx).max_b_frames = 0;
                } else if allow_bframes && rc.b_frames > 0 {
                    (*ctx).max_b_frames = rc.b_frames as i32;
                    set_opt(p, "b_ref_mode", if rc.b_frames >= 3 { "middle" } else { "disabled" });
                }
                if !high_fps && rc.lookahead > 0 {
                    set_opt(p, "rc-lookahead", &rc.lookahead.to_string());
                }
                (*ctx).bit_rate = 0;
                (*ctx).rc_max_rate = maxrate;
                (*ctx).rc_buffer_size = (maxrate * 2) as i32;
            }
            Backend::Amf => {
                let quality = if high_fps {
                    "speed"
                } else {
                    match rc.quality_tier {
                        0 => "speed",
                        1 => "balanced",
                        _ => "quality",
                    }
                };
                set_opt(p, "usage", if high_fps { "lowlatency" } else { "transcoding" });
                set_opt(p, "quality", quality);
                set_opt(p, "rc", "cqp");
                set_opt(p, "vbaq", "0");
                set_opt(p, "qp_i", &rc.cq.to_string());
                set_opt(p, "qp_p", &(rc.cq + 2).to_string());
                if choice.codec == Codec::H264 {
                    set_opt(p, "qp_b", &(rc.cq + 3).to_string());
                }
            }
            Backend::Qsv => {
                set_opt(
                    p,
                    "preset",
                    if high_fps {
                        "veryfast"
                    } else if rc.quality_tier >= 2 {
                        "slow"
                    } else {
                        "fast"
                    },
                );
                set_opt(p, "global_quality", &rc.cq.to_string());
                if !high_fps && allow_bframes && rc.b_frames > 0 {
                    (*ctx).max_b_frames = rc.b_frames.min(2) as i32;
                }
            }
            Backend::Software => {
                (*ctx).bit_rate = (maxrate * 6 / 10).max(1_500_000);
                (*ctx).rc_max_rate = maxrate;
                (*ctx).max_b_frames = 0;
            }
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
            if let Some((ref dctx, ref stex)) = self.sw_staging {
                let raw_ptr = frame.texture_ptr();
                if let Some(src_tex) = anl_gpu::borrow_texture(&raw_ptr) {
                    dctx.CopySubresourceRegion(stex, 0, 0, 0, 0, src_tex, frame.slice(), None);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if dctx.Map(stex, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                        let _ = ff::av_frame_make_writable(self.sw_frame);
                        let (w, h) = (self.width as usize, self.height as usize);
                        let src_y = mapped.pData as *const u8;
                        let pitch = mapped.RowPitch as usize;
                        let dst_y = (*self.sw_frame).data[0];
                        let dy_stride = (*self.sw_frame).linesize[0] as usize;
                        for y in 0..h {
                            ptr::copy_nonoverlapping(src_y.add(y * pitch), dst_y.add(y * dy_stride), w);
                        }
                        let src_uv = src_y.add(h * pitch);
                        let dst_u = (*self.sw_frame).data[1];
                        let dst_v = (*self.sw_frame).data[2];
                        let du_stride = (*self.sw_frame).linesize[1] as usize;
                        let dv_stride = (*self.sw_frame).linesize[2] as usize;
                        for y in 0..(h / 2) {
                            let row = src_uv.add(y * pitch);
                            let urow = dst_u.add(y * du_stride);
                            let vrow = dst_v.add(y * dv_stride);
                            for x in 0..(w / 2) {
                                *urow.add(x) = *row.add(x * 2);
                                *vrow.add(x) = *row.add(x * 2 + 1);
                            }
                        }
                        dctx.Unmap(stex, 0);
                    }
                }
                (*self.sw_frame).pts = pts_90k;
                (*self.sw_frame).pict_type = if force_keyframe {
                    ff::AV_PICTURE_TYPE_I as _
                } else {
                    ff::AV_PICTURE_TYPE_NONE as _
                };
                (*self.sw_frame).color_range = ff::AVCOL_RANGE_MPEG as _;
                (*self.sw_frame).colorspace = ff::AVCOL_SPC_BT709 as _;
                let r = ff::avcodec_send_frame(self.ctx, self.sw_frame);
                if r < 0 && r != ff::AVERROR_EAGAIN {
                    return Err(ffe("avcodec_send_frame(sw)", r));
                }
                return self.drain(sink);
            }

            (*frame.frame).pts = pts_90k;
            (*frame.frame).pict_type = if force_keyframe {
                ff::AV_PICTURE_TYPE_I as _
            } else {
                ff::AV_PICTURE_TYPE_NONE as _
            };
            if force_keyframe {
                (*frame.frame).flags |= ff::AV_FRAME_FLAG_KEY as i32;
            } else {
                (*frame.frame).flags &= !(ff::AV_FRAME_FLAG_KEY as i32);
            }
            (*frame.frame).color_range = ff::AVCOL_RANGE_MPEG as _;
            (*frame.frame).colorspace = ff::AVCOL_SPC_BT709 as _;
            let r = ff::avcodec_send_frame(self.ctx, frame.frame);
            if r < 0 && r != ff::AVERROR_EAGAIN {
                return Err(ffe("avcodec_send_frame", r));
            }
            self.drain(sink)
        }
    }

    pub fn flush(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        unsafe {
            let r = ff::avcodec_send_frame(self.ctx, ptr::null());
            if r < 0 && r != ff::AVERROR_EOF_CODE {
                return Err(ffe("flush send_frame", r));
            }
            self.drain(sink)
        }
    }

    unsafe fn drain(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        let default_dur = (VIDEO_TIME_BASE / self.fps.max(1) as i32).max(1) as i64;
        loop {
            let r = ff::avcodec_receive_packet(self.ctx, self.pkt);
            if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF_CODE {
                return Ok(());
            }
            if r < 0 {
                return Err(ffe("avcodec_receive_packet", r));
            }
            let p = &*self.pkt;
            let data = std::slice::from_raw_parts(p.data, p.size as usize).to_vec();
            let pts = p.pts;
            let dts = if p.dts == ff::NOPTS { pts } else { p.dts };
            let pts_us = (pts as i128 * 1_000_000 / VIDEO_TIME_BASE as i128) as i64;
            sink(EncodedPacket {
                kind: StreamKind::Video,
                data,
                pts,
                dts,
                duration: if p.duration > 0 { p.duration } else { default_dur },
                pts_us,
                keyframe: p.flags & ff::AV_PKT_FLAG_KEY as i32 != 0,
            });
            ff::av_packet_unref(self.pkt);
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            if !self.sw_frame.is_null() {
                ff::av_frame_free(&mut self.sw_frame);
            }
            ff::av_packet_free(&mut self.pkt);
            ff::avcodec_free_context(&mut self.ctx);
            ff::av_buffer_unref(&mut self.hw_frames);
            ff::av_buffer_unref(&mut self.hw_device);
        }
    }
}

/// Opus audio encoder (`libopus`), 48 kHz stereo float32 -> VBR 96–128 kbps.
pub struct AudioEncoder {
    ctx: *mut ff::AVCodecContext,
    frame: *mut ff::AVFrame,
    pkt: *mut ff::AVPacket,
    pub kind: StreamKind,
    pub params: AudioStreamParams,
    sample_cursor: i64,
}

unsafe impl Send for AudioEncoder {}

impl AudioEncoder {
    pub fn new(kind: StreamKind, title: &str, bitrate_kbps: u32) -> Result<Self> {
        unsafe {
            let cname = CString::new("libopus").unwrap();
            let codec = ff::avcodec_find_encoder_by_name(cname.as_ptr());
            if codec.is_null() {
                return Err(Error::Ffmpeg("libopus encoder not found in FFmpeg build".into()));
            }
            let mut ctx = ff::avcodec_alloc_context3(codec);
            if ctx.is_null() {
                return Err(Error::msg("avcodec_alloc_context3(libopus) failed"));
            }
            (*ctx).sample_rate = OPUS_SAMPLE_RATE as i32;
            ff::av_channel_layout_default(&mut (*ctx).ch_layout, 2);
            (*ctx).sample_fmt = ff::AV_SAMPLE_FMT_FLT as _;
            (*ctx).bit_rate = (bitrate_kbps.clamp(32, 256) as i64) * 1000;
            (*ctx).time_base = ff::rational(1, OPUS_SAMPLE_RATE as i32);
            (*ctx).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;

            set_opt((*ctx).priv_data, "vbr", "constrained");
            set_opt((*ctx).priv_data, "application", "audio");
            set_opt((*ctx).priv_data, "frame_duration", "20");

            let r = ff::avcodec_open2(ctx, codec, ptr::null_mut());
            if r < 0 {
                ff::avcodec_free_context(&mut ctx);
                return Err(ffe("avcodec_open2(libopus)", r));
            }

            let extradata = if (*ctx).extradata.is_null() || (*ctx).extradata_size <= 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*ctx).extradata, (*ctx).extradata_size as usize).to_vec()
            };

            let mut frame = ff::av_frame_alloc();
            (*frame).nb_samples = OPUS_FRAME_SAMPLES as i32;
            (*frame).format = ff::AV_SAMPLE_FMT_FLT as _;
            (*frame).sample_rate = OPUS_SAMPLE_RATE as i32;
            ff::av_channel_layout_copy(&mut (*frame).ch_layout, &(*ctx).ch_layout);
            let r = ff::av_frame_get_buffer(frame, 0);
            if r < 0 {
                ff::av_frame_free(&mut frame);
                ff::avcodec_free_context(&mut ctx);
                return Err(ffe("av_frame_get_buffer(audio)", r));
            }

            let params = AudioStreamParams {
                kind,
                title: title.into(),
                sample_rate: OPUS_SAMPLE_RATE,
                channels: 2,
                bitrate_kbps,
                extradata,
                time_base: (1, OPUS_SAMPLE_RATE as i32),
            };
            Ok(Self {
                ctx,
                frame,
                pkt: ff::av_packet_alloc(),
                kind,
                params,
                sample_cursor: 0,
            })
        }
    }

    /// Encode exactly `OPUS_FRAME_SAMPLES * 2` interleaved stereo `f32` samples
    /// at the given wall-clock `pts_samples` (48 kHz ticks). If `pts_samples` is
    /// `None`, advances monotonically from the internal sample cursor.
    pub fn encode_frame(
        &mut self,
        interleaved_stereo: &[f32],
        pts_samples: Option<i64>,
        sink: &mut dyn FnMut(EncodedPacket),
    ) -> Result<()> {
        debug_assert_eq!(interleaved_stereo.len(), OPUS_FRAME_SAMPLES * 2);
        unsafe {
            let r = ff::av_frame_make_writable(self.frame);
            if r < 0 {
                return Err(ffe("av_frame_make_writable(audio)", r));
            }
            let dst = (*self.frame).data[0] as *mut f32;
            ptr::copy_nonoverlapping(interleaved_stereo.as_ptr(), dst, interleaved_stereo.len());
            let pts = pts_samples.unwrap_or(self.sample_cursor);
            self.sample_cursor = pts + OPUS_FRAME_SAMPLES as i64;
            (*self.frame).pts = pts;
            let r = ff::avcodec_send_frame(self.ctx, self.frame);
            if r < 0 && r != ff::AVERROR_EAGAIN {
                return Err(ffe("avcodec_send_frame(audio)", r));
            }
            self.drain(sink)
        }
    }

    pub fn flush(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        unsafe {
            let r = ff::avcodec_send_frame(self.ctx, ptr::null());
            if r < 0 && r != ff::AVERROR_EOF_CODE {
                return Err(ffe("flush audio", r));
            }
            self.drain(sink)
        }
    }

    unsafe fn drain(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        loop {
            let r = ff::avcodec_receive_packet(self.ctx, self.pkt);
            if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF_CODE {
                return Ok(());
            }
            if r < 0 {
                return Err(ffe("avcodec_receive_packet(audio)", r));
            }
            let p = &*self.pkt;
            let data = std::slice::from_raw_parts(p.data, p.size as usize).to_vec();
            let pts = p.pts;
            let dts = if p.dts == ff::NOPTS { pts } else { p.dts };
            let pts_us = (pts as i128 * 1_000_000 / OPUS_SAMPLE_RATE as i128) as i64;
            sink(EncodedPacket {
                kind: self.kind,
                data,
                pts,
                dts,
                duration: if p.duration > 0 { p.duration } else { OPUS_FRAME_SAMPLES as i64 },
                pts_us,
                keyframe: true,
            });
            ff::av_packet_unref(self.pkt);
        }
    }
}

impl Drop for AudioEncoder {
    fn drop(&mut self) {
        unsafe {
            ff::av_packet_free(&mut self.pkt);
            ff::av_frame_free(&mut self.frame);
            ff::avcodec_free_context(&mut self.ctx);
        }
    }
}
