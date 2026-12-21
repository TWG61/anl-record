//! Video encoding through FFmpeg (libav): the graphics card's encoder (NVENC / AMF / QSV on
//! Windows, NVENC / VAAPI on Linux) or the processor (`libopenh264`), plus Opus audio.

use anl_core::{
    AudioStreamParams, Backend, Codec, EncodedPacket, EncoderDevice, Error, RateControl, Result, StreamKind,
    SystemLoad,
};
use anl_ffmpeg_sys as ff;
use std::ffi::{c_void, CString};
use std::ptr;
use std::sync::OnceLock;

#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
pub use d3d11::{HwFrame, VideoEncoder};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{vaapi_device, vaapi_vendor, VideoEncoder};

/// Video clock base: 90,000 Hz divides 24/25/30/50/60/120/144/240 FPS cleanly.
pub const VIDEO_TIME_BASE: i32 = 90_000;
/// Opus audio sample rate and frame size (20 ms exact).
pub const OPUS_SAMPLE_RATE: u32 = 48_000;
pub const OPUS_FRAME_SAMPLES: usize = 960;

/// The processor's H.264 encoder.
pub const SOFTWARE_ENCODER: &str = "libopenh264";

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
        (Codec::Av1, Backend::Vaapi) => "av1_vaapi",
        (Codec::Hevc, Backend::Vaapi) => "hevc_vaapi",
        (Codec::H264, Backend::Vaapi) => "h264_vaapi",
        (_, Backend::Software) => SOFTWARE_ENCODER,
    }
}

pub(crate) fn ffe(ctx: &str, code: i32) -> Error {
    Error::Ffmpeg(format!("{ctx}: {} ({code})", ff::err_string(code)))
}

pub(crate) unsafe fn set_opt(obj: *mut c_void, key: &str, val: &str) -> bool {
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
        return software_encoder().into_iter().collect();
    }
    let mut found = Vec::new();
    for codec in Codec::PREFERENCE {
        let name = encoder_name(codec, backend);
        if probe_one(name, backend) {
            found.push(EncoderChoice { codec, backend, name });
        }
    }
    found
}

/// The processor's encoder, if this FFmpeg build has one that opens.
pub fn software_encoder() -> Option<EncoderChoice> {
    static SW: OnceLock<Option<EncoderChoice>> = OnceLock::new();
    *SW.get_or_init(|| {
        probe_one(SOFTWARE_ENCODER, Backend::Software).then_some(EncoderChoice {
            codec: Codec::H264,
            backend: Backend::Software,
            name: SOFTWARE_ENCODER,
        })
    })
}

fn probe_one(name: &str, backend: Backend) -> bool {
    #[cfg(target_os = "linux")]
    if backend == Backend::Vaapi {
        return linux::probe_vaapi(name);
    }
    unsafe {
        ff::av_log_set_level(ff::AV_LOG_QUIET as i32);
        let cname = CString::new(name).unwrap();
        let enc = ff::avcodec_find_encoder_by_name(cname.as_ptr());
        if enc.is_null() {
            ff::av_log_set_level(ff::AV_LOG_WARNING as i32);
            return false;
        }
        let mut ctx = ff::avcodec_alloc_context3(enc);
        if ctx.is_null() {
            ff::av_log_set_level(ff::AV_LOG_WARNING as i32);
            return false;
        }
        (*ctx).width = 1280;
        (*ctx).height = 720;
        (*ctx).time_base = ff::rational(1, 60);
        (*ctx).framerate = ff::rational(60, 1);
        (*ctx).pix_fmt = match backend {
            Backend::Software => ff::AV_PIX_FMT_YUV420P as _,
            _ => ff::AV_PIX_FMT_NV12 as _,
        };
        let ok = ff::avcodec_open2(ctx, enc, ptr::null_mut()) >= 0;
        ff::avcodec_free_context(&mut ctx);
        ff::av_log_set_level(ff::AV_LOG_WARNING as i32);
        ok
    }
}

/// The best hardware encoder of the graphics card with `vendor_id`, if it has one.
pub fn select_hardware(available: &[EncoderChoice], vendor_id: u32, preferred: Option<Codec>) -> Option<EncoderChoice> {
    let backend = Backend::from_vendor_id(vendor_id)?;
    let mine: Vec<_> = available.iter().filter(|e| e.backend == backend).copied().collect();
    if let Some(p) = preferred {
        if let Some(e) = mine.iter().find(|e| e.codec == p) {
            return Some(*e);
        }
        if !mine.is_empty() {
            log::warn!("requested codec {} unavailable on {}, falling back", p.label(), backend.label());
        }
    }
    Codec::PREFERENCE
        .into_iter()
        .find_map(|c| mine.iter().find(|e| e.codec == c).copied())
}

/// Pick the best zero-copy hardware encoder for the GPU with `vendor_id`.
/// Only falls back to the processor on PCs/VMs with no usable hardware encoder.
pub fn select_encoder(available: &[EncoderChoice], vendor_id: u32, preferred: Option<Codec>) -> Result<EncoderChoice> {
    if let Some(e) = select_hardware(available, vendor_id, preferred) {
        return Ok(e);
    }
    if let Some(sw) = software_encoder() {
        log::warn!("no hardware encoder available for vendor 0x{vendor_id:04X}; using the processor");
        return Ok(sw);
    }
    Err(Error::NoEncoder)
}

/// The encoder for a recording, following the user's choice of device.
///
/// `size` is the recorded picture (width, height, fps). `load` is only asked in
/// automatic mode on a machine that has both kinds of encoder.
pub fn pick_encoder(
    available: &[EncoderChoice],
    vendor_id: u32,
    preferred: Option<Codec>,
    device: EncoderDevice,
    size: (u32, u32, u32),
    load: impl FnOnce() -> Option<SystemLoad>,
) -> Result<EncoderChoice> {
    let hw = select_hardware(available, vendor_id, preferred);
    let sw = software_encoder();
    let pick = match device {
        EncoderDevice::Cpu => {
            if sw.is_none() {
                log::warn!("the processor encoder does not open here; using the graphics card");
            }
            sw.or(hw)
        }
        EncoderDevice::Gpu => {
            if hw.is_none() {
                log::warn!("no graphics card encoder here; using the processor");
            }
            hw.or(sw)
        }
        EncoderDevice::Auto => match (hw, sw) {
            (Some(h), Some(s)) => {
                let (w, ht, fps) = size;
                match load() {
                    Some(l) if l.prefers_cpu(w, ht, fps) => {
                        log::info!("automatic: the graphics card is busy ({l:?}); the processor encodes");
                        Some(s)
                    }
                    l => {
                        log::info!("automatic: the graphics card encodes ({l:?})");
                        Some(h)
                    }
                }
            }
            (h, s) => h.or(s),
        },
    };
    pick.ok_or(Error::NoEncoder)
}

/// Rate control and speed settings for each encoder family.
pub(crate) unsafe fn configure(ctx: *mut ff::AVCodecContext, choice: EncoderChoice, fps: u32, rc: RateControl) {
    let p = (*ctx).priv_data;
    let maxrate = rc.maxrate_kbps as i64 * 1000;
    let high_fps = fps > 60;
    match choice.backend {
        Backend::Nvenc => {
            // Only the dedicated encoder chip works here. B-frames, lookahead and AQ would run on
            // the same 3D/compute units the game needs; p4 and up double the chip's load.
            let preset = if high_fps {
                match rc.quality_tier {
                    0 | 1 => "p1",
                    _ => "p2",
                }
            } else {
                match rc.quality_tier {
                    0 => "p1",
                    1 => "p2",
                    _ => "p3",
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
            set_opt(p, "preset", if high_fps || rc.quality_tier < 2 { "veryfast" } else { "fast" });
            set_opt(p, "global_quality", &rc.cq.to_string());
        }
        Backend::Vaapi => {
            // Constant quality works on every VAAPI driver (Intel, AMD, and the others).
            set_opt(p, "rc_mode", "CQP");
            (*ctx).global_quality = rc.cq as i32;
            set_opt(p, "async_depth", "2");
            // Higher levels are faster on drivers that have more than one speed.
            (*ctx).compression_level = match rc.quality_tier {
                0 => 7,
                1 => 4,
                _ => 1,
            };
        }
        Backend::Software => {
            (*ctx).bit_rate = (maxrate * 6 / 10).max(1_500_000);
            (*ctx).rc_max_rate = maxrate;
            // A few threads keep up with 1080p60 without taking the whole processor from a game.
            // OpenH264 only spreads work over threads when the picture is cut into as many slices.
            let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
            let threads = (cores / 3).clamp(1, 4) as i32;
            (*ctx).thread_count = threads;
            (*ctx).slices = threads;
        }
    }
}

/// Pull every finished packet out of `ctx`.
pub(crate) unsafe fn drain_video(
    ctx: *mut ff::AVCodecContext,
    pkt: *mut ff::AVPacket,
    fps: u32,
    sink: &mut dyn FnMut(EncodedPacket),
) -> Result<()> {
    let default_dur = (VIDEO_TIME_BASE / fps.max(1) as i32).max(1) as i64;
    loop {
        let r = ff::avcodec_receive_packet(ctx, pkt);
        if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF_CODE {
            return Ok(());
        }
        if r < 0 {
            return Err(ffe("avcodec_receive_packet", r));
        }
        let p = &*pkt;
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
        ff::av_packet_unref(pkt);
    }
}

/// Settings shared by every video encoder before it is opened.
pub(crate) unsafe fn base_context(
    codec: *const ff::AVCodec,
    choice: EncoderChoice,
    width: u32,
    height: u32,
    fps: u32,
    rc: RateControl,
    force_short_gop: bool,
) -> *mut ff::AVCodecContext {
    let ctx = ff::avcodec_alloc_context3(codec);
    let gop_secs = if force_short_gop { rc.gop_secs.min(2) } else { rc.gop_secs };
    (*ctx).width = width as i32;
    (*ctx).height = height as i32;
    (*ctx).time_base = ff::rational(1, VIDEO_TIME_BASE);
    (*ctx).framerate = ff::rational(fps as i32, 1);
    (*ctx).gop_size = (fps * gop_secs.max(1)) as i32;
    (*ctx).max_b_frames = 0;
    (*ctx).color_range = ff::AVCOL_RANGE_MPEG as _;
    (*ctx).colorspace = ff::AVCOL_SPC_BT709 as _;
    (*ctx).color_primaries = ff::AVCOL_PRI_BT709 as _;
    (*ctx).color_trc = ff::AVCOL_TRC_BT709 as _;
    (*ctx).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
    configure(ctx, choice, fps, rc);
    ctx
}

/// The codec headers (SPS/PPS, ...) an opened encoder wrote for the container.
pub(crate) unsafe fn extradata(ctx: *const ff::AVCodecContext) -> Vec<u8> {
    if (*ctx).extradata.is_null() || (*ctx).extradata_size <= 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts((*ctx).extradata, (*ctx).extradata_size as usize).to_vec()
    }
}

/// Marks a frame as a keyframe request (or not) before it is sent.
pub(crate) unsafe fn stamp_frame(frame: *mut ff::AVFrame, pts_90k: i64, force_keyframe: bool) {
    (*frame).pts = pts_90k;
    (*frame).pict_type = if force_keyframe { ff::AV_PICTURE_TYPE_I as _ } else { ff::AV_PICTURE_TYPE_NONE as _ };
    if force_keyframe {
        (*frame).flags |= ff::AV_FRAME_FLAG_KEY as i32;
    } else {
        (*frame).flags &= !(ff::AV_FRAME_FLAG_KEY as i32);
    }
    (*frame).color_range = ff::AVCOL_RANGE_MPEG as _;
    (*frame).colorspace = ff::AVCOL_SPC_BT709 as _;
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

            let extradata = extradata(ctx);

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
