//! Pure in-process libavcodec/libavformat media utilities:
//! - Video metadata probing (replaces ffprobe.exe)
//! - Keyframe JPEG thumbnail extraction (replaces ffmpeg.exe + swscale + avfilter)
//! - H.264+AAC compatibility export & SVT-AV1 compact optimizer (in-process)

use anl_core::i18n::{tr, Text};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use std::collections::HashMap;
use std::ffi::CString;
use std::path::Path;
use std::ptr;

pub(crate) fn cpath(p: &Path) -> Result<CString> {
    let s = p.to_str().ok_or_else(|| Error::msg("path is not valid UTF-8"))?;
    CString::new(s).map_err(|_| Error::msg("path contains NUL"))
}

pub(crate) fn ffe(ctx: &str, code: i32) -> Error {
    Error::Ffmpeg(format!("{ctx}: {} ({code})", ff::err_string(code)))
}

pub(crate) struct InFmt(pub(crate) *mut ff::AVFormatContext);
impl Drop for InFmt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ff::avformat_close_input(&mut self.0) };
        }
    }
}

pub(crate) struct CodecCtx(pub(crate) *mut ff::AVCodecContext);
impl Drop for CodecCtx {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ff::avcodec_free_context(&mut self.0) };
        }
    }
}

pub(crate) struct FrameGuard(pub(crate) *mut ff::AVFrame);
impl Drop for FrameGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ff::av_frame_free(&mut self.0) };
        }
    }
}

pub(crate) struct PktGuard(pub(crate) *mut ff::AVPacket);
impl Drop for PktGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ff::av_packet_free(&mut self.0) };
        }
    }
}

/// Probe `(duration_secs, width, height, codec_label)` directly via `libavformat`.
pub fn probe_video_meta(video_path: &Path) -> (f64, u32, u32, String) {
    let Ok(cp) = cpath(video_path) else {
        return (0.0, 0, 0, String::new());
    };
    unsafe {
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        if ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut()) < 0 || raw.is_null() {
            return (0.0, 0, 0, String::new());
        }
        let fmt = InFmt(raw);
        let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());
        let dur = if (*fmt.0).duration > 0 && (*fmt.0).duration != ff::NOPTS {
            (*fmt.0).duration as f64 / ff::AV_TIME_BASE as f64
        } else {
            0.0
        };
        let n = (*fmt.0).nb_streams as usize;
        for i in 0..n {
            let st = *(*fmt.0).streams.add(i);
            let par = (*st).codecpar;
            if (*par).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ {
                let codec = match (*par).codec_id as u32 {
                    x if x == ff::AV_CODEC_ID_HEVC as u32 => "HEVC",
                    x if x == ff::AV_CODEC_ID_H264 as u32 => "H.264",
                    x if x == ff::AV_CODEC_ID_AV1 as u32 => "AV1",
                    _ => "VIDEO",
                };
                return (dur, (*par).width.max(0) as u32, (*par).height.max(0) as u32, codec.into());
            }
        }
        (dur, 0, 0, String::new())
    }
}

/// The marked moments of a video in seconds (its chapters, except one that begins with the video).
pub fn read_marks(video_path: &Path) -> Vec<f64> {
    let Ok(cp) = cpath(video_path) else {
        return Vec::new();
    };
    unsafe {
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        if ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut()) < 0 || raw.is_null() {
            return Vec::new();
        }
        let fmt = InFmt(raw);
        let mut marks: Vec<f64> = (0..(*fmt.0).nb_chapters as usize)
            .map(|i| *(*fmt.0).chapters.add(i))
            .filter(|c| (**c).time_base.den > 0)
            .map(|c| (*c).start as f64 * (*c).time_base.num as f64 / (*c).time_base.den as f64)
            .filter(|s| *s >= 0.05)
            .collect();
        marks.sort_by(f64::total_cmp);
        marks
    }
}

/// Decode one keyframe near `min(1.0s, dur*0.25)`, scale to 480px wide in pure
/// Rust, and write a compact JPEG thumbnail via `libavcodec` MJPEG.
pub fn extract_thumbnail_jpeg(video_path: &Path, dst_jpg: &Path, duration_secs: f64) -> Result<()> {
    let cp = cpath(video_path)?;
    unsafe {
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 || raw.is_null() {
            return Err(ffe("open thumbnail input", r));
        }
        let fmt = InFmt(raw);
        let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());

        let mut vidx = -1i32;
        for i in 0..(*fmt.0).nb_streams as usize {
            let st = *(*fmt.0).streams.add(i);
            if (*(*st).codecpar).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ {
                vidx = i as i32;
                break;
            }
        }
        if vidx < 0 {
            return Err(Error::msg(tr(Text::NoVideoInFile)));
        }
        let st = *(*fmt.0).streams.add(vidx as usize);
        let par = (*st).codecpar;
        let dec = ff::avcodec_find_decoder((*par).codec_id);
        if dec.is_null() {
            return Err(Error::msg("no decoder for video"));
        }
        let dctx = CodecCtx(ff::avcodec_alloc_context3(dec));
        ff::avcodec_parameters_to_context(dctx.0, par);
        let r = ff::avcodec_open2(dctx.0, dec, ptr::null_mut());
        if r < 0 {
            return Err(ffe("open decoder", r));
        }

        let seek_secs = if duration_secs > 2.5 { 1.0 } else { (duration_secs * 0.2).max(0.0) };
        if seek_secs > 0.1 {
            let tb = (*st).time_base;
            if tb.num > 0 {
                let ts = (seek_secs * tb.den as f64 / tb.num as f64) as i64;
                let _ = ff::av_seek_frame(fmt.0, vidx, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
            }
        }

        let pkt = PktGuard(ff::av_packet_alloc());
        let frame = FrameGuard(ff::av_frame_alloc());
        let mut got_frame = false;
        let mut reads = 0u32;
        while reads < 180 && ff::av_read_frame(fmt.0, pkt.0) >= 0 {
            reads += 1;
            if (*pkt.0).stream_index == vidx {
                if ff::avcodec_send_packet(dctx.0, pkt.0) >= 0 && ff::avcodec_receive_frame(dctx.0, frame.0) == 0 {
                    got_frame = true;
                    ff::av_packet_unref(pkt.0);
                    break;
                }
            }
            ff::av_packet_unref(pkt.0);
        }
        if !got_frame {
            let _ = ff::avcodec_send_packet(dctx.0, ptr::null());
            if ff::avcodec_receive_frame(dctx.0, frame.0) == 0 {
                got_frame = true;
            }
        }
        if !got_frame {
            return Err(Error::msg("could not decode thumbnail frame"));
        }

        let sw = (*frame.0).width as usize;
        let sh = (*frame.0).height as usize;
        if sw < 4 || sh < 4 {
            return Err(Error::msg("invalid frame dimensions"));
        }
        let dw = (sw.min(480) & !1).max(16);
        let dh = (((sh * dw) / sw) & !1).max(16);

        let jpg_enc = ff::avcodec_find_encoder(ff::AV_CODEC_ID_MJPEG);
        if jpg_enc.is_null() {
            return Err(Error::msg("MJPEG encoder not found"));
        }
        let ectx = CodecCtx(ff::avcodec_alloc_context3(jpg_enc));
        (*ectx.0).width = dw as i32;
        (*ectx.0).height = dh as i32;
        (*ectx.0).time_base = ff::rational(1, 25);
        (*ectx.0).pix_fmt = ff::AV_PIX_FMT_YUVJ420P as _;
        (*ectx.0).color_range = ff::AVCOL_RANGE_JPEG as _;
        (*ectx.0).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
        (*ectx.0).global_quality = (5 * ff::FF_QP2LAMBDA) as i32;
        let r = ff::avcodec_open2(ectx.0, jpg_enc, ptr::null_mut());
        if r < 0 {
            return Err(ffe("open MJPEG encoder", r));
        }

        let out_frame = FrameGuard(ff::av_frame_alloc());
        (*out_frame.0).format = ff::AV_PIX_FMT_YUVJ420P as _;
        (*out_frame.0).width = dw as i32;
        (*out_frame.0).height = dh as i32;
        (*out_frame.0).quality = (5 * ff::FF_QP2LAMBDA) as i32;
        let r = ff::av_frame_get_buffer(out_frame.0, 0);
        if r < 0 {
            return Err(ffe("alloc thumb frame", r));
        }

        // Fast nearest/box downsample YUV420P or NV12 -> YUVJ420P (expanding limited TV range 16..235 -> 0..255).
        downsample_to_yuvj420p(frame.0, out_frame.0, sw, sh, dw, dh);

        let r = ff::avcodec_send_frame(ectx.0, out_frame.0);
        if r < 0 {
            return Err(ffe("send thumb frame", r));
        }
        let out_pkt = PktGuard(ff::av_packet_alloc());
        let r = ff::avcodec_receive_packet(ectx.0, out_pkt.0);
        if r < 0 {
            return Err(ffe("receive thumb jpeg", r));
        }
        let bytes = std::slice::from_raw_parts((*out_pkt.0).data, (*out_pkt.0).size as usize);
        std::fs::write(dst_jpg, bytes)?;
        Ok(())
    }
}

unsafe fn downsample_to_yuvj420p(
    src: *const ff::AVFrame,
    dst: *mut ff::AVFrame,
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
) {
    let is_nv12 = (*src).format == ff::AV_PIX_FMT_NV12 as i32;
    let sy = (*src).data[0];
    let sl0 = (*src).linesize[0] as usize;
    let dy = (*dst).data[0];
    let dl0 = (*dst).linesize[0] as usize;
    for y in 0..dh {
        let src_y = (y * sh) / dh;
        let srow = sy.add(src_y * sl0);
        let drow = dy.add(y * dl0);
        for x in 0..dw {
            let v = *srow.add((x * sw) / dw) as i32;
            // Expand TV range (16..235) -> full JPEG range (0..255).
            let full = (((v - 16) * 255) / 219).clamp(0, 255) as u8;
            *drow.add(x) = full;
        }
    }

    let (scw, sch, dcw, dch) = (sw / 2, sh / 2, dw / 2, dh / 2);
    let du = (*dst).data[1];
    let dv = (*dst).data[2];
    let dlu = (*dst).linesize[1] as usize;
    let dlv = (*dst).linesize[2] as usize;
    if is_nv12 {
        let suv = (*src).data[1];
        let sluv = (*src).linesize[1] as usize;
        for y in 0..dch {
            let srow = suv.add(((y * sch) / dch) * sluv);
            let durow = du.add(y * dlu);
            let dvrow = dv.add(y * dlv);
            for x in 0..dcw {
                let sx = (x * scw) / dcw;
                *durow.add(x) = *srow.add(sx * 2);
                *dvrow.add(x) = *srow.add(sx * 2 + 1);
            }
        }
    } else {
        let su = (*src).data[1];
        let sv = (*src).data[2];
        let slu = (*src).linesize[1] as usize;
        let slv = (*src).linesize[2] as usize;
        for y in 0..dch {
            let sy_c = (y * sch) / dch;
            let surow = su.add(sy_c * slu);
            let svrow = sv.add(sy_c * slv);
            let durow = du.add(y * dlu);
            let dvrow = dv.add(y * dlv);
            for x in 0..dcw {
                let sx = (x * scw) / dcw;
                *durow.add(x) = *surow.add(sx);
                *dvrow.add(x) = *svrow.add(sx);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TranscodeKind {
    H264Compat,
    SvtAv1,
}

pub(crate) unsafe fn set_opt(obj: *mut std::ffi::c_void, k: &str, v: &str) {
    if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
        let _ = ff::av_opt_set(obj, ck.as_ptr(), cv.as_ptr(), 0);
    }
}

unsafe fn open_video_encoder(kind: TranscodeKind, w: i32, h: i32, fps: i32) -> Result<(CodecCtx, i32)> {
    let candidates: &[(&str, i32)] = match kind {
        TranscodeKind::H264Compat => &[
            ("h264_nvenc", ff::AV_PIX_FMT_NV12 as i32),
            ("h264_amf", ff::AV_PIX_FMT_NV12 as i32),
            ("libopenh264", ff::AV_PIX_FMT_YUV420P as i32),
        ],
        TranscodeKind::SvtAv1 => &[("libsvtav1", ff::AV_PIX_FMT_YUV420P as i32)],
    };
    let mut last_err = String::from(tr(Text::NoCopyEncoder));
    for &(name, pix_fmt) in candidates {
        let cn = CString::new(name).unwrap();
        let enc = ff::avcodec_find_encoder_by_name(cn.as_ptr());
        if enc.is_null() {
            continue;
        }
        let ctx = CodecCtx(ff::avcodec_alloc_context3(enc));
        (*ctx.0).width = w;
        (*ctx.0).height = h;
        (*ctx.0).time_base = ff::rational(1, 90_000);
        (*ctx.0).framerate = ff::rational(fps.max(1), 1);
        (*ctx.0).pix_fmt = pix_fmt;
        (*ctx.0).gop_size = (fps.max(1) * 3).min(240);
        (*ctx.0).color_range = ff::AVCOL_RANGE_MPEG as _;
        (*ctx.0).colorspace = ff::AVCOL_SPC_BT709 as _;
        (*ctx.0).color_primaries = ff::AVCOL_PRI_BT709 as _;
        (*ctx.0).color_trc = ff::AVCOL_TRC_BT709 as _;
        (*ctx.0).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;

        let p = (*ctx.0).priv_data;
        match name {
            "h264_nvenc" => {
                set_opt(p, "preset", "p5");
                set_opt(p, "rc", "vbr");
                set_opt(p, "cq", "24");
                (*ctx.0).bit_rate = 0;
                (*ctx.0).max_b_frames = 2;
            }
            "h264_amf" => {
                set_opt(p, "quality", "balanced");
                set_opt(p, "rc", "cqp");
                set_opt(p, "qp_i", "24");
                set_opt(p, "qp_p", "26");
            }
            "libopenh264" => {
                (*ctx.0).bit_rate = 5_000_000;
            }
            "libsvtav1" => {
                set_opt(p, "preset", "7");
                set_opt(p, "crf", "35");
            }
            _ => {}
        }
        let r = ff::avcodec_open2(ctx.0, enc, ptr::null_mut());
        if r >= 0 {
            return Ok((ctx, pix_fmt));
        }
        last_err = format!("{name}: {}", ff::err_string(r));
    }
    Err(Error::Ffmpeg(last_err))
}

pub(crate) unsafe fn copy_yuv_frame(src: *const ff::AVFrame, dst: *mut ff::AVFrame, dst_fmt: i32) {
    let w = (*src).width as usize;
    let h = (*src).height as usize;
    let src_nv12 = (*src).format == ff::AV_PIX_FMT_NV12 as i32;
    let dst_nv12 = dst_fmt == ff::AV_PIX_FMT_NV12 as i32;

    // Copy Y plane
    for y in 0..h {
        ptr::copy_nonoverlapping(
            (*src).data[0].add(y * (*src).linesize[0] as usize),
            (*dst).data[0].add(y * (*dst).linesize[0] as usize),
            w,
        );
    }
    let (cw, ch) = (w / 2, h / 2);
    match (src_nv12, dst_nv12) {
        (true, true) => {
            for y in 0..ch {
                ptr::copy_nonoverlapping(
                    (*src).data[1].add(y * (*src).linesize[1] as usize),
                    (*dst).data[1].add(y * (*dst).linesize[1] as usize),
                    w,
                );
            }
        }
        (false, false) => {
            for y in 0..ch {
                ptr::copy_nonoverlapping(
                    (*src).data[1].add(y * (*src).linesize[1] as usize),
                    (*dst).data[1].add(y * (*dst).linesize[1] as usize),
                    cw,
                );
                ptr::copy_nonoverlapping(
                    (*src).data[2].add(y * (*src).linesize[2] as usize),
                    (*dst).data[2].add(y * (*dst).linesize[2] as usize),
                    cw,
                );
            }
        }
        (false, true) => {
            // YUV420P -> NV12
            for y in 0..ch {
                let su = (*src).data[1].add(y * (*src).linesize[1] as usize);
                let sv = (*src).data[2].add(y * (*src).linesize[2] as usize);
                let duv = (*dst).data[1].add(y * (*dst).linesize[1] as usize);
                for x in 0..cw {
                    *duv.add(x * 2) = *su.add(x);
                    *duv.add(x * 2 + 1) = *sv.add(x);
                }
            }
        }
        (true, false) => {
            // NV12 -> YUV420P
            for y in 0..ch {
                let suv = (*src).data[1].add(y * (*src).linesize[1] as usize);
                let du = (*dst).data[1].add(y * (*dst).linesize[1] as usize);
                let dv = (*dst).data[2].add(y * (*dst).linesize[2] as usize);
                for x in 0..cw {
                    *du.add(x) = *suv.add(x * 2);
                    *dv.add(x) = *suv.add(x * 2 + 1);
                }
            }
        }
    }
}

pub(crate) struct AudioTranscoder {
    pub(crate) dec: CodecCtx,
    pub(crate) enc: CodecCtx,
    pub(crate) out_stream_idx: i32,
    fifo_l: Vec<f32>,
    fifo_r: Vec<f32>,
    frame: FrameGuard,
    pts: i64,
}

impl AudioTranscoder {
    pub(crate) unsafe fn new(in_par: *const ff::AVCodecParameters, out_stream: *mut ff::AVStream, out_idx: i32) -> Result<Self> {
        let dec_c = ff::avcodec_find_decoder((*in_par).codec_id);
        if dec_c.is_null() {
            return Err(Error::msg("audio decoder not found"));
        }
        let dec = CodecCtx(ff::avcodec_alloc_context3(dec_c));
        ff::avcodec_parameters_to_context(dec.0, in_par);
        let r = ff::avcodec_open2(dec.0, dec_c, ptr::null_mut());
        if r < 0 {
            return Err(ffe("open audio decoder", r));
        }

        let aac_c = ff::avcodec_find_encoder(ff::AV_CODEC_ID_AAC);
        if aac_c.is_null() {
            return Err(Error::msg("AAC encoder not found"));
        }
        let enc = CodecCtx(ff::avcodec_alloc_context3(aac_c));
        let sr = (*dec.0).sample_rate.max(48_000);
        (*enc.0).sample_rate = sr;
        ff::av_channel_layout_default(&mut (*enc.0).ch_layout, 2);
        (*enc.0).sample_fmt = ff::AV_SAMPLE_FMT_FLTP as _;
        (*enc.0).bit_rate = 160_000;
        (*enc.0).time_base = ff::rational(1, sr);
        (*enc.0).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        let r = ff::avcodec_open2(enc.0, aac_c, ptr::null_mut());
        if r < 0 {
            return Err(ffe("open AAC encoder", r));
        }
        ff::avcodec_parameters_from_context((*out_stream).codecpar, enc.0);
        (*out_stream).time_base = (*enc.0).time_base;

        let frame = FrameGuard(ff::av_frame_alloc());
        (*frame.0).nb_samples = (*enc.0).frame_size.max(1024);
        (*frame.0).format = ff::AV_SAMPLE_FMT_FLTP as _;
        (*frame.0).sample_rate = sr;
        ff::av_channel_layout_copy(&mut (*frame.0).ch_layout, &(*enc.0).ch_layout);
        ff::av_frame_get_buffer(frame.0, 0);

        Ok(Self {
            dec,
            enc,
            out_stream_idx: out_idx,
            fifo_l: Vec::with_capacity(4096),
            fifo_r: Vec::with_capacity(4096),
            frame,
            pts: 0,
        })
    }

    pub(crate) unsafe fn push_decoded(&mut self, f: *const ff::AVFrame) {
        let n = (*f).nb_samples as usize;
        let ch = (*f).ch_layout.nb_channels.max(1) as usize;
        match (*f).format {
            x if x == ff::AV_SAMPLE_FMT_FLTP as i32 => {
                let p0 = (*f).data[0] as *const f32;
                let p1 = if ch >= 2 && !(*f).data[1].is_null() { (*f).data[1] as *const f32 } else { p0 };
                self.fifo_l.extend_from_slice(std::slice::from_raw_parts(p0, n));
                self.fifo_r.extend_from_slice(std::slice::from_raw_parts(p1, n));
            }
            x if x == ff::AV_SAMPLE_FMT_FLT as i32 => {
                let p = (*f).data[0] as *const f32;
                for i in 0..n {
                    self.fifo_l.push(*p.add(i * ch));
                    self.fifo_r.push(*p.add(i * ch + (1.min(ch - 1))));
                }
            }
            x if x == ff::AV_SAMPLE_FMT_S16 as i32 => {
                let p = (*f).data[0] as *const i16;
                for i in 0..n {
                    self.fifo_l.push(*p.add(i * ch) as f32 / 32768.0);
                    self.fifo_r.push(*p.add(i * ch + (1.min(ch - 1))) as f32 / 32768.0);
                }
            }
            _ => {}
        }
    }

    pub(crate) unsafe fn encode_available(
        &mut self,
        ofmt: *mut ff::AVFormatContext,
        out_pkt: *mut ff::AVPacket,
        flush: bool,
    ) -> Result<()> {
        let fsize = (*self.enc.0).frame_size.max(1024) as usize;
        while self.fifo_l.len() >= fsize {
            ff::av_frame_make_writable(self.frame.0);
            ptr::copy_nonoverlapping(self.fifo_l.as_ptr(), (*self.frame.0).data[0] as *mut f32, fsize);
            ptr::copy_nonoverlapping(self.fifo_r.as_ptr(), (*self.frame.0).data[1] as *mut f32, fsize);
            self.fifo_l.drain(..fsize);
            self.fifo_r.drain(..fsize);
            (*self.frame.0).nb_samples = fsize as i32;
            (*self.frame.0).pts = self.pts;
            self.pts += fsize as i64;
            if ff::avcodec_send_frame(self.enc.0, self.frame.0) >= 0 {
                self.drain(ofmt, out_pkt)?;
            }
        }
        if flush {
            let _ = ff::avcodec_send_frame(self.enc.0, ptr::null());
            self.drain(ofmt, out_pkt)?;
        }
        Ok(())
    }

    unsafe fn drain(&mut self, ofmt: *mut ff::AVFormatContext, out_pkt: *mut ff::AVPacket) -> Result<()> {
        let ost = *(*ofmt).streams.add(self.out_stream_idx as usize);
        while ff::avcodec_receive_packet(self.enc.0, out_pkt) == 0 {
            ff::av_packet_rescale_ts(out_pkt, (*self.enc.0).time_base, (*ost).time_base);
            (*out_pkt).stream_index = self.out_stream_idx;
            let r = ff::av_interleaved_write_frame(ofmt, out_pkt);
            if r < 0 {
                return Err(ffe("write AAC packet", r));
            }
        }
        Ok(())
    }
}

/// In-process video transcoding (`H264Compat` or `SvtAv1`) into a `+faststart` MP4.
pub fn transcode_mp4(src: &Path, dst: &Path, kind: TranscodeKind) -> Result<()> {
    let csrc = cpath(src)?;
    let cdst = cpath(dst)?;
    unsafe {
        let mut raw_in: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut raw_in, csrc.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 || raw_in.is_null() {
            return Err(ffe("open transcode input", r));
        }
        let ifmt = InFmt(raw_in);
        let r = ff::avformat_find_stream_info(ifmt.0, ptr::null_mut());
        if r < 0 {
            return Err(ffe("find_stream_info", r));
        }

        let mut ofmt: *mut ff::AVFormatContext = ptr::null_mut();
        let mp4 = CString::new("mp4").unwrap();
        let r = ff::avformat_alloc_output_context2(&mut ofmt, ptr::null(), mp4.as_ptr(), cdst.as_ptr());
        if r < 0 || ofmt.is_null() {
            return Err(ffe("alloc mp4 output", r));
        }

        let mut v_in_idx: i32 = -1;
        let mut v_dec: Option<CodecCtx> = None;
        let mut v_enc: Option<CodecCtx> = None;
        let mut v_enc_fmt = ff::AV_PIX_FMT_YUV420P as i32;
        let mut v_out_idx = 0i32;

        let mut a_copy_map: HashMap<i32, i32> = HashMap::new();
        let mut a_trans: HashMap<i32, AudioTranscoder> = HashMap::new();

        for i in 0..(*ifmt.0).nb_streams as usize {
            let ist = *(*ifmt.0).streams.add(i);
            let ipar = (*ist).codecpar;
            if (*ipar).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ && v_in_idx < 0 {
                let dec_c = ff::avcodec_find_decoder((*ipar).codec_id);
                if dec_c.is_null() {
                    ff::avformat_free_context(ofmt);
                    return Err(Error::msg("video decoder not found"));
                }
                let dc = CodecCtx(ff::avcodec_alloc_context3(dec_c));
                ff::avcodec_parameters_to_context(dc.0, ipar);
                let r = ff::avcodec_open2(dc.0, dec_c, ptr::null_mut());
                if r < 0 {
                    ff::avformat_free_context(ofmt);
                    return Err(ffe("open video decoder", r));
                }
                let fps = if (*ist).avg_frame_rate.den > 0 && (*ist).avg_frame_rate.num > 0 {
                    ((*ist).avg_frame_rate.num / (*ist).avg_frame_rate.den).clamp(15, 240)
                } else {
                    60
                };
                let (ec, fmt_out) = match open_video_encoder(kind, (*ipar).width & !1, (*ipar).height & !1, fps) {
                    Ok(v) => v,
                    Err(e) => {
                        ff::avformat_free_context(ofmt);
                        return Err(e);
                    }
                };
                let ost = ff::avformat_new_stream(ofmt, ptr::null());
                ff::avcodec_parameters_from_context((*ost).codecpar, ec.0);
                (*ost).time_base = (*ec.0).time_base;
                (*ost).avg_frame_rate = (*ist).avg_frame_rate;
                v_out_idx = (*ost).index;
                v_in_idx = i as i32;
                v_dec = Some(dc);
                v_enc = Some(ec);
                v_enc_fmt = fmt_out;
            } else if (*ipar).codec_type == ff::AVMEDIA_TYPE_AUDIO as _ {
                let ost = ff::avformat_new_stream(ofmt, ptr::null());
                if !(*ist).metadata.is_null() {
                    ff::av_dict_copy(&mut (*ost).metadata, (*ist).metadata, 0);
                }
                if kind == TranscodeKind::H264Compat && (*ipar).codec_id != ff::AV_CODEC_ID_AAC as _ {
                    if let Ok(at) = AudioTranscoder::new(ipar, ost, (*ost).index) {
                        a_trans.insert(i as i32, at);
                    }
                } else {
                    ff::avcodec_parameters_copy((*ost).codecpar, ipar);
                    (*(*ost).codecpar).codec_tag = 0;
                    a_copy_map.insert(i as i32, (*ost).index);
                }
            }
        }

        ff::copy_chapters(ifmt.0, ofmt);

        let (Some(v_dec), Some(v_enc)) = (v_dec, v_enc) else {
            ff::avformat_free_context(ofmt);
            return Err(Error::msg(tr(Text::NoVideoInFile)));
        };

        let r = ff::avio_open(&mut (*ofmt).pb, cdst.as_ptr(), ff::AVIO_FLAG_WRITE as i32);
        if r < 0 {
            ff::avformat_free_context(ofmt);
            return Err(ffe("open output mp4", r));
        }
        let mut opts: *mut ff::AVDictionary = ptr::null_mut();
        let (mk, mv) = (CString::new("movflags").unwrap(), CString::new("+faststart").unwrap());
        ff::av_dict_set(&mut opts, mk.as_ptr(), mv.as_ptr(), 0);
        let r = ff::avformat_write_header(ofmt, &mut opts);
        ff::av_dict_free(&mut opts);
        if r < 0 {
            ff::avio_closep(&mut (*ofmt).pb);
            ff::avformat_free_context(ofmt);
            return Err(ffe("write mp4 header", r));
        }

        let in_pkt = PktGuard(ff::av_packet_alloc());
        let out_pkt = PktGuard(ff::av_packet_alloc());
        let dec_frame = FrameGuard(ff::av_frame_alloc());
        let conv_frame = FrameGuard(ff::av_frame_alloc());
        (*conv_frame.0).format = v_enc_fmt;
        (*conv_frame.0).width = (*v_enc.0).width;
        (*conv_frame.0).height = (*v_enc.0).height;
        ff::av_frame_get_buffer(conv_frame.0, 0);

        let v_ist = *(*ifmt.0).streams.add(v_in_idx as usize);
        let v_ost = *(*ofmt).streams.add(v_out_idx as usize);
        let mut last_v_dts: Option<i64> = None;

        let drain_video = |v_enc: &CodecCtx, out_pkt: &PktGuard, last_dts: &mut Option<i64>| -> Result<()> {
            while ff::avcodec_receive_packet(v_enc.0, out_pkt.0) == 0 {
                ff::av_packet_rescale_ts(out_pkt.0, (*v_enc.0).time_base, (*v_ost).time_base);
                if (*out_pkt.0).dts == ff::NOPTS {
                    (*out_pkt.0).dts = (*out_pkt.0).pts;
                }
                if let Some(prev) = *last_dts {
                    if (*out_pkt.0).dts <= prev {
                        (*out_pkt.0).dts = prev + 1;
                        if (*out_pkt.0).pts < (*out_pkt.0).dts {
                            (*out_pkt.0).pts = (*out_pkt.0).dts;
                        }
                    }
                }
                *last_dts = Some((*out_pkt.0).dts);
                (*out_pkt.0).stream_index = v_out_idx;
                let r = ff::av_interleaved_write_frame(ofmt, out_pkt.0);
                if r < 0 {
                    return Err(ffe("write video packet", r));
                }
            }
            Ok(())
        };

        let mut loop_err: Option<Error> = None;
        while ff::av_read_frame(ifmt.0, in_pkt.0) >= 0 {
            let si = (*in_pkt.0).stream_index;
            if si == v_in_idx {
                if ff::avcodec_send_packet(v_dec.0, in_pkt.0) >= 0 {
                    while ff::avcodec_receive_frame(v_dec.0, dec_frame.0) == 0 {
                        ff::av_frame_make_writable(conv_frame.0);
                        copy_yuv_frame(dec_frame.0, conv_frame.0, v_enc_fmt);
                        let pts = ff::av_rescale_q((*dec_frame.0).pts, (*v_ist).time_base, (*v_enc.0).time_base);
                        (*conv_frame.0).pts = pts;
                        (*conv_frame.0).pict_type = ff::AV_PICTURE_TYPE_NONE as _;
                        if ff::avcodec_send_frame(v_enc.0, conv_frame.0) >= 0 {
                            if let Err(e) = drain_video(&v_enc, &out_pkt, &mut last_v_dts) {
                                loop_err = Some(e);
                                break;
                            }
                        }
                    }
                }
            } else if let Some(&out_idx) = a_copy_map.get(&si) {
                let ist = *(*ifmt.0).streams.add(si as usize);
                let ost = *(*ofmt).streams.add(out_idx as usize);
                ff::av_packet_rescale_ts(in_pkt.0, (*ist).time_base, (*ost).time_base);
                (*in_pkt.0).stream_index = out_idx;
                (*in_pkt.0).pos = -1;
                let r = ff::av_interleaved_write_frame(ofmt, in_pkt.0);
                if r < 0 {
                    loop_err = Some(ffe("copy audio packet", r));
                }
                continue;
            } else if let Some(at) = a_trans.get_mut(&si) {
                if ff::avcodec_send_packet(at.dec.0, in_pkt.0) >= 0 {
                    while ff::avcodec_receive_frame(at.dec.0, dec_frame.0) == 0 {
                        at.push_decoded(dec_frame.0);
                    }
                    if let Err(e) = at.encode_available(ofmt, out_pkt.0, false) {
                        loop_err = Some(e);
                    }
                }
            }
            ff::av_packet_unref(in_pkt.0);
            if loop_err.is_some() {
                break;
            }
        }

        if loop_err.is_none() {
            // Flush video decoder & encoder
            let _ = ff::avcodec_send_packet(v_dec.0, ptr::null());
            while ff::avcodec_receive_frame(v_dec.0, dec_frame.0) == 0 {
                ff::av_frame_make_writable(conv_frame.0);
                copy_yuv_frame(dec_frame.0, conv_frame.0, v_enc_fmt);
                (*conv_frame.0).pts = ff::av_rescale_q((*dec_frame.0).pts, (*v_ist).time_base, (*v_enc.0).time_base);
                let _ = ff::avcodec_send_frame(v_enc.0, conv_frame.0);
                let _ = drain_video(&v_enc, &out_pkt, &mut last_v_dts);
            }
            let _ = ff::avcodec_send_frame(v_enc.0, ptr::null());
            let _ = drain_video(&v_enc, &out_pkt, &mut last_v_dts);
            for at in a_trans.values_mut() {
                let _ = ff::avcodec_send_packet(at.dec.0, ptr::null());
                while ff::avcodec_receive_frame(at.dec.0, dec_frame.0) == 0 {
                    at.push_decoded(dec_frame.0);
                }
                let _ = at.encode_available(ofmt, out_pkt.0, true);
            }
        }

        let tr = ff::av_write_trailer(ofmt);
        ff::avio_closep(&mut (*ofmt).pb);
        ff::avformat_free_context(ofmt);
        if let Some(e) = loop_err {
            return Err(e);
        }
        if tr < 0 {
            return Err(ffe("write trailer", tr));
        }
        Ok(())
    }
}
