//! Pure in-process libavcodec/libavformat media utilities:
//! - Video metadata probing (replaces ffprobe.exe)
//! - One writer for finished files and live streams, and one opener for the video encoders
//! - H.264+AAC compatibility export & SVT-AV1 compact optimizer (in-process)

use crate::jobs::Job;
use crate::sound::{open_decoder, AacWriter};
use anl_core::i18n::{tr, Text};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use std::collections::HashMap;
use std::ffi::{c_int, c_void, CString};
use std::io::Write;
use std::path::Path;
use std::ptr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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

/// What a video file says about itself. All empty if it cannot be read.
#[derive(Debug, Clone, Default)]
pub(crate) struct VideoMeta {
    pub(crate) duration_secs: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fps: u32,
    pub(crate) audio_tracks: u32,
    pub(crate) codec: String,
}

pub(crate) fn probe_video_meta(video_path: &Path) -> VideoMeta {
    let mut meta = VideoMeta::default();
    let Ok(cp) = cpath(video_path) else {
        return meta;
    };
    unsafe {
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        if ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut()) < 0 || raw.is_null() {
            return meta;
        }
        let fmt = InFmt(raw);
        let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());
        if (*fmt.0).duration > 0 && (*fmt.0).duration != ff::NOPTS {
            meta.duration_secs = (*fmt.0).duration as f64 / ff::AV_TIME_BASE as f64;
        }
        for i in 0..(*fmt.0).nb_streams as usize {
            let st = *(*fmt.0).streams.add(i);
            let par = (*st).codecpar;
            if (*par).codec_type == ff::AVMEDIA_TYPE_AUDIO as _ {
                meta.audio_tracks += 1;
            } else if (*par).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ && meta.codec.is_empty() {
                meta.codec = match (*par).codec_id as u32 {
                    x if x == ff::AV_CODEC_ID_HEVC as u32 => "HEVC",
                    x if x == ff::AV_CODEC_ID_H264 as u32 => "H.264",
                    x if x == ff::AV_CODEC_ID_AV1 as u32 => "AV1",
                    _ => "VIDEO",
                }
                .into();
                meta.width = (*par).width.max(0) as u32;
                meta.height = (*par).height.max(0) as u32;
                let rate = (*st).avg_frame_rate;
                if rate.num > 0 && rate.den > 0 {
                    meta.fps = (rate.num as f64 / rate.den as f64).round() as u32;
                }
            }
        }
    }
    meta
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

pub(crate) unsafe fn copy_yuv_frame(src: *const ff::AVFrame, dst: *mut ff::AVFrame, dst_fmt: i32) {
    let w = (*src).width.min((*dst).width) as usize;
    let h = (*src).height.min((*dst).height) as usize;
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

// ─────────────────────────── Writing ───────────────────────────

/// Takes a live stream; tells when the other side has gone.
struct Sink<'a> {
    to: &'a mut dyn Write,
    gone: bool,
}

unsafe extern "C" fn write_to_sink(opaque: *mut c_void, buf: *const u8, size: c_int) -> c_int {
    let sink = &mut *(opaque as *mut Sink);
    if sink.gone || size <= 0 {
        return ff::AVERROR_EOF_CODE;
    }
    if sink.to.write_all(std::slice::from_raw_parts(buf, size as usize)).is_err() {
        sink.gone = true;
        return ff::AVERROR_EOF_CODE;
    }
    size
}

/// An MP4 being written, into a file or into a live stream. Closed however the work ends.
pub(crate) struct Output<'a> {
    pub(crate) ctx: *mut ff::AVFormatContext,
    pub(crate) pkt: PktGuard,
    path: Option<CString>,
    sink: Option<Box<Sink<'a>>>,
}

impl<'a> Output<'a> {
    unsafe fn new(path: Option<CString>) -> Result<Self> {
        let mut ctx: *mut ff::AVFormatContext = ptr::null_mut();
        let mp4 = CString::new("mp4").unwrap();
        let name = path.as_ref().map_or(ptr::null(), |p| p.as_ptr());
        let r = ff::avformat_alloc_output_context2(&mut ctx, ptr::null(), mp4.as_ptr(), name);
        if r < 0 || ctx.is_null() {
            return Err(ffe("alloc mp4 output", r));
        }
        Ok(Self { ctx, pkt: PktGuard(ff::av_packet_alloc()), path, sink: None })
    }

    pub(crate) fn file(path: &Path) -> Result<Self> {
        unsafe { Self::new(Some(cpath(path)?)) }
    }

    pub(crate) fn live(to: &'a mut dyn Write) -> Result<Self> {
        const BUF: usize = 64 * 1024;
        unsafe {
            let mut out = Self::new(None)?;
            let mut sink = Box::new(Sink { to, gone: false });
            let buf = ff::av_malloc(BUF) as *mut u8;
            let opaque = &mut *sink as *mut Sink as *mut c_void;
            let pb = ff::avio_alloc_context(buf, BUF as c_int, 1, opaque, None, Some(write_to_sink), None);
            if pb.is_null() {
                ff::av_free(buf as *mut c_void);
                return Err(Error::msg("no memory for the stream"));
            }
            (*out.ctx).pb = pb;
            (*out.ctx).flags |= ff::AVFMT_FLAG_CUSTOM_IO as i32;
            out.sink = Some(sink);
            Ok(out)
        }
    }

    /// Once all streams are known.
    pub(crate) unsafe fn begin(&mut self) -> Result<()> {
        if let Some(p) = &self.path {
            let r = ff::avio_open(&mut (*self.ctx).pb, p.as_ptr(), ff::AVIO_FLAG_WRITE as i32);
            if r < 0 {
                return Err(ffe("open output mp4", r));
            }
        }
        let options: &[(&str, &str)] = match self.sink {
            None => &[("movflags", "+faststart")],
            Some(_) => &[("movflags", "frag_keyframe+empty_moov+default_base_moof"), ("frag_duration", "250000")],
        };
        let mut opts: *mut ff::AVDictionary = ptr::null_mut();
        for (k, v) in options {
            let (k, v) = (CString::new(*k).unwrap(), CString::new(*v).unwrap());
            ff::av_dict_set(&mut opts, k.as_ptr(), v.as_ptr(), 0);
        }
        let r = ff::avformat_write_header(self.ctx, &mut opts);
        ff::av_dict_free(&mut opts);
        if r < 0 { Err(ffe("write mp4 header", r)) } else { Ok(()) }
    }

    pub(crate) unsafe fn finish(self) -> Result<()> {
        let r = ff::av_write_trailer(self.ctx);
        // A full disk can show itself as late as here.
        let io = if (*self.ctx).pb.is_null() { 0 } else { (*(*self.ctx).pb).error };
        if r < 0 {
            Err(ffe("write trailer", r))
        } else if io < 0 {
            Err(ffe("write file", io))
        } else {
            Ok(())
        }
    }
}

impl Drop for Output<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.sink.is_some() {
                let mut pb = (*self.ctx).pb;
                (*self.ctx).pb = ptr::null_mut();
                ff::av_freep(&mut (*pb).buffer as *mut *mut u8 as *mut c_void);
                ff::avio_context_free(&mut pb);
            } else if !(*self.ctx).pb.is_null() {
                ff::avio_closep(&mut (*self.ctx).pb);
            }
            ff::avformat_free_context(self.ctx);
        }
    }
}

/// What a new video is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// The copy that plays everywhere.
    Share,
    /// The small AV1 copy.
    Small,
    /// Edits.
    Best,
    Good,
    Light,
    /// Watched while it is being made.
    Live,
}

unsafe fn set_opt(obj: *mut c_void, k: &str, v: &str) {
    if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
        let _ = ff::av_opt_set(obj, ck.as_ptr(), cv.as_ptr(), 0);
    }
}

/// The NVIDIA card, held open for what is watched while it is being made: opening it takes most of
/// a second, an encoder on an open card a tenth of one.
struct Card {
    dev: *mut ff::AVBufferRef,
    used: Instant,
}

unsafe impl Send for Card {}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe { ff::av_buffer_unref(&mut self.dev) };
    }
}

static CARD: Mutex<Option<Card>> = Mutex::new(None);
/// It takes memory games want, so it is let go again after this.
const CARD_IDLE: Duration = Duration::from_secs(60);

/// Another hold on the open card; null without such a card.
unsafe fn card() -> *mut ff::AVBufferRef {
    let mut held = CARD.lock().unwrap();
    if held.is_none() {
        let mut dev = ptr::null_mut();
        let cuda = ff::AV_HWDEVICE_TYPE_CUDA;
        if ff::av_hwdevice_ctx_create(&mut dev, cuda, ptr::null(), ptr::null_mut(), 0) < 0 || dev.is_null() {
            return ptr::null_mut();
        }
        *held = Some(Card { dev, used: Instant::now() });
        let _ = std::thread::Builder::new().name("anl-media-card".into()).spawn(|| loop {
            std::thread::sleep(CARD_IDLE / 4);
            let mut held = CARD.lock().unwrap();
            let Some(card) = held.as_mut() else { return };
            if ff::av_buffer_get_ref_count(card.dev) > 1 {
                card.used = Instant::now();
            } else if card.used.elapsed() >= CARD_IDLE {
                *held = None;
                return;
            }
        });
    }
    let Some(card) = held.as_mut() else { return ptr::null_mut() };
    card.used = Instant::now();
    ff::av_buffer_ref(card.dev)
}

/// Opens the card in the background, so that playing starts at once.
pub(crate) fn warm_card() {
    let _ = std::thread::Builder::new().name("anl-media-warm".into()).spawn(|| unsafe {
        let mut hold = card();
        ff::av_buffer_unref(&mut hold);
    });
}

unsafe fn open_video_encoder(look: Look, w: i32, h: i32, fps: i32) -> Result<(CodecCtx, i32)> {
    let candidates: &[(&str, i32)] = match look {
        Look::Small => &[("libsvtav1", ff::AV_PIX_FMT_YUV420P as i32)],
        _ => &[
            ("h264_nvenc", ff::AV_PIX_FMT_NV12 as i32),
            ("h264_amf", ff::AV_PIX_FMT_NV12 as i32),
            ("libopenh264", ff::AV_PIX_FMT_YUV420P as i32),
        ],
    };
    let live = look == Look::Live;
    // Quality steps for the graphics card (lower is better), bits per pixel for the processor.
    let (step, bits) = match look {
        Look::Best => (19, 0.14),
        Look::Good => (23, 0.09),
        Look::Light => (29, 0.045),
        Look::Share | Look::Small | Look::Live => (24, 0.065),
    };
    let fps = fps.max(1);
    let mut last_err = String::from(tr(if live { Text::PreviewFailed } else { Text::NoCopyEncoder }));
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
        (*ctx.0).framerate = ff::rational(fps, 1);
        (*ctx.0).pix_fmt = pix_fmt;
        // Jumping in the finished video goes from complete picture to complete picture.
        (*ctx.0).gop_size = if live { fps.clamp(15, 60) } else { (fps * 2).min(240) };
        (*ctx.0).max_b_frames = 0;
        (*ctx.0).color_range = ff::AVCOL_RANGE_MPEG as _;
        (*ctx.0).colorspace = ff::AVCOL_SPC_BT709 as _;
        (*ctx.0).color_primaries = ff::AVCOL_PRI_BT709 as _;
        (*ctx.0).color_trc = ff::AVCOL_TRC_BT709 as _;
        (*ctx.0).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;

        let p = (*ctx.0).priv_data;
        match name {
            "h264_nvenc" => {
                set_opt(p, "preset", if live { "p2" } else { "p5" });
                if live {
                    set_opt(p, "tune", "ll");
                    (*ctx.0).hw_device_ctx = card();
                }
                set_opt(p, "rc", "vbr");
                set_opt(p, "cq", &step.to_string());
                (*ctx.0).bit_rate = 0;
                (*ctx.0).max_b_frames = if live { 0 } else { 2 };
            }
            "h264_amf" => {
                set_opt(p, "quality", if live { "speed" } else { "balanced" });
                set_opt(p, "rc", "cqp");
                set_opt(p, "qp_i", &step.to_string());
                set_opt(p, "qp_p", &(step + 2).to_string());
            }
            "libopenh264" => {
                let rate = w as f64 * h as f64 * fps as f64 * bits;
                (*ctx.0).bit_rate = rate.clamp(1_500_000.0, 60_000_000.0) as i64;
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
        if live {
            // A card that was reset does not come back; the next attempt opens it anew.
            *CARD.lock().unwrap() = None;
        }
    }
    Err(if live { Error::msg(tr(Text::PreviewFailed)) } else { Error::Ffmpeg(last_err) })
}

/// Pictures on their way into an output. Times are in 1/90000 second.
pub(crate) struct VideoWriter {
    enc: CodecCtx,
    stream: i32,
    format: i32,
    frame: FrameGuard,
    last_dts: Option<i64>,
    last_pts: i64,
    /// Still holds pictures, and works them off before it closes.
    slow_to_close: bool,
}

struct Closing(#[allow(dead_code)] CodecCtx);

// Nobody else uses it any more.
unsafe impl Send for Closing {}

impl Drop for VideoWriter {
    fn drop(&mut self) {
        // That takes the AV1 encoder several seconds. Whoever stopped the work, mostly to delete
        // the video, does not have to wait for it.
        if self.slow_to_close {
            let closing = Closing(CodecCtx(std::mem::replace(&mut self.enc.0, ptr::null_mut())));
            let _ = std::thread::Builder::new().name("anl-media-close".into()).spawn(move || drop(closing));
        }
    }
}

impl VideoWriter {
    pub(crate) unsafe fn new(out: &Output, look: Look, w: i32, h: i32, fps: i32) -> Result<Self> {
        let (enc, format) = open_video_encoder(look, w, h, fps)?;
        let st = ff::avformat_new_stream(out.ctx, ptr::null());
        ff::avcodec_parameters_from_context((*st).codecpar, enc.0);
        (*st).time_base = (*enc.0).time_base;
        (*st).avg_frame_rate = ff::rational(fps.max(1), 1);
        let frame = crate::picture::new_frame(w as usize, h as usize, format)?;
        Ok(Self { enc, stream: (*st).index, format, frame, last_dts: None, last_pts: i64::MIN, slow_to_close: look == Look::Small })
    }

    pub(crate) unsafe fn push(&mut self, out: &Output, picture: *const ff::AVFrame, pts: i64) -> Result<()> {
        ff::av_frame_make_writable(self.frame.0);
        copy_yuv_frame(picture, self.frame.0, self.format);
        // Encoders refuse two pictures for the same moment.
        self.last_pts = pts.max(self.last_pts.saturating_add(1));
        (*self.frame.0).pts = self.last_pts;
        (*self.frame.0).pict_type = ff::AV_PICTURE_TYPE_NONE as _;
        let r = ff::avcodec_send_frame(self.enc.0, self.frame.0);
        if r < 0 {
            return Err(ffe("encode picture", r));
        }
        self.drain(out)
    }

    pub(crate) unsafe fn finish(&mut self, out: &Output) -> Result<()> {
        let _ = ff::avcodec_send_frame(self.enc.0, ptr::null());
        self.drain(out)?;
        self.slow_to_close = false;
        Ok(())
    }

    unsafe fn drain(&mut self, out: &Output) -> Result<()> {
        let pkt = out.pkt.0;
        let st = *(*out.ctx).streams.add(self.stream as usize);
        while ff::avcodec_receive_packet(self.enc.0, pkt) == 0 {
            ff::av_packet_rescale_ts(pkt, (*self.enc.0).time_base, (*st).time_base);
            if (*pkt).dts == ff::NOPTS {
                (*pkt).dts = (*pkt).pts;
            }
            if let Some(prev) = self.last_dts {
                (*pkt).dts = (*pkt).dts.max(prev + 1);
                (*pkt).pts = (*pkt).pts.max((*pkt).dts);
            }
            self.last_dts = Some((*pkt).dts);
            (*pkt).stream_index = self.stream;
            let r = ff::av_interleaved_write_frame(out.ctx, pkt);
            if r < 0 {
                return Err(ffe("write video packet", r));
            }
        }
        Ok(())
    }
}

// ─────────────────────────── Copies ───────────────────────────

/// What happens to one audio track of the original.
enum AudioWay {
    Copy(i32),
    Aac { dec: CodecCtx, writer: AacWriter },
}

/// A copy of a whole video in another format, all its tracks included.
pub(crate) fn transcode_mp4(src: &Path, dst: &Path, look: Look, job: &Job) -> Result<()> {
    let csrc = cpath(src)?;
    unsafe {
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut raw, csrc.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 || raw.is_null() {
            return Err(ffe("open transcode input", r));
        }
        let input = InFmt(raw);
        let r = ff::avformat_find_stream_info(input.0, ptr::null_mut());
        if r < 0 {
            return Err(ffe("find_stream_info", r));
        }
        let total = (*input.0).duration.max(1) as f64 / ff::AV_TIME_BASE as f64;

        let mut out = Output::file(dst)?;
        let mut video: Option<(i32, CodecCtx, VideoWriter)> = None;
        let mut audio: HashMap<i32, AudioWay> = HashMap::new();
        for i in 0..(*input.0).nb_streams as i32 {
            let ist = *(*input.0).streams.add(i as usize);
            let par = (*ist).codecpar;
            if (*par).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ && video.is_none() {
                let codec = ff::avcodec_find_decoder((*par).codec_id);
                if codec.is_null() {
                    return Err(Error::msg("video decoder not found"));
                }
                let dec = CodecCtx(ff::avcodec_alloc_context3(codec));
                ff::avcodec_parameters_to_context(dec.0, par);
                (*dec.0).pkt_timebase = (*ist).time_base;
                (*dec.0).thread_count = 0;
                let r = ff::avcodec_open2(dec.0, codec, ptr::null_mut());
                if r < 0 {
                    return Err(ffe("open video decoder", r));
                }
                let rate = (*ist).avg_frame_rate;
                let fps = if rate.den > 0 && rate.num > 0 { (rate.num / rate.den).clamp(15, 240) } else { 60 };
                video = Some((i, dec, VideoWriter::new(&out, look, (*par).width & !1, (*par).height & !1, fps)?));
            } else if (*par).codec_type == ff::AVMEDIA_TYPE_AUDIO as _ {
                let ost = ff::avformat_new_stream(out.ctx, ptr::null());
                if !(*ist).metadata.is_null() {
                    ff::av_dict_copy(&mut (*ost).metadata, (*ist).metadata, 0);
                }
                let way = if look == Look::Share && (*par).codec_id != ff::AV_CODEC_ID_AAC as _ {
                    let dec = open_decoder(par, (*ist).time_base)?;
                    let rate = (*dec.0).sample_rate.max(8_000);
                    AudioWay::Aac { dec, writer: AacWriter::new(ost, rate)? }
                } else {
                    ff::avcodec_parameters_copy((*ost).codecpar, par);
                    (*(*ost).codecpar).codec_tag = 0;
                    AudioWay::Copy((*ost).index)
                };
                audio.insert(i, way);
            }
        }
        let Some((v_idx, v_dec, mut writer)) = video else {
            return Err(Error::msg(tr(Text::NoVideoInFile)));
        };
        ff::copy_chapters(input.0, out.ctx);
        out.begin()?;

        let pkt = PktGuard(ff::av_packet_alloc());
        let frame = FrameGuard(ff::av_frame_alloc());
        let v_tb = (*(*(*input.0).streams.add(v_idx as usize))).time_base;
        let mut eof = false;
        while !eof {
            job.go_on()?;
            eof = ff::av_read_frame(input.0, pkt.0) < 0;
            // At the end the decoder still holds the last few pictures.
            let (from, data) = if eof { (v_idx, ptr::null()) } else { ((*pkt.0).stream_index, pkt.0 as *const _) };
            if from == v_idx {
                let _ = ff::avcodec_send_packet(v_dec.0, data);
                while ff::avcodec_receive_frame(v_dec.0, frame.0) == 0 {
                    let best = (*frame.0).best_effort_timestamp;
                    let pts = ff::av_rescale_q(if best != ff::NOPTS { best } else { (*frame.0).pts }, v_tb, ff::rational(1, 90_000));
                    writer.push(&out, frame.0, pts)?;
                    job.set_progress(pts as f64 / 90_000.0 / total);
                }
            } else {
                match audio.get_mut(&from) {
                    Some(AudioWay::Copy(to)) => {
                        let ist = *(*input.0).streams.add(from as usize);
                        let ost = *(*out.ctx).streams.add(*to as usize);
                        ff::av_packet_rescale_ts(pkt.0, (*ist).time_base, (*ost).time_base);
                        (*pkt.0).stream_index = *to;
                        (*pkt.0).pos = -1;
                        let r = ff::av_interleaved_write_frame(out.ctx, pkt.0);
                        if r < 0 {
                            return Err(ffe("copy audio packet", r));
                        }
                    }
                    Some(AudioWay::Aac { dec, writer }) => {
                        let _ = ff::avcodec_send_packet(dec.0, data);
                        while ff::avcodec_receive_frame(dec.0, frame.0) == 0 {
                            writer.push_frame(frame.0);
                        }
                        writer.write(out.ctx, out.pkt.0, false)?;
                    }
                    None => {}
                }
            }
            ff::av_packet_unref(pkt.0);
        }
        writer.finish(&out)?;
        for way in audio.values_mut() {
            if let AudioWay::Aac { dec, writer } = way {
                let _ = ff::avcodec_send_packet(dec.0, ptr::null());
                while ff::avcodec_receive_frame(dec.0, frame.0) == 0 {
                    writer.push_frame(frame.0);
                }
                writer.write(out.ctx, out.pkt.0, true)?;
            }
        }
        out.finish()
    }
}
