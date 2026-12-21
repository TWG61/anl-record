//! Linux: pictures arrive in the computer's memory (4 bytes a pixel) and libswscale turns
//! them into what the encoder takes, on a few threads: NV12 for NVENC and VA-API (VA-API
//! then gets it on the card), YUV 4:2:0 for OpenH264. A picture of another shape is fitted
//! in with black bars, so a resized window never stretches the video.

use crate::{base_context, drain_video, extradata, ffe, stamp_frame, EncoderChoice, VIDEO_TIME_BASE};
use anl_core::{Backend, CpuFrame, EncodedPacket, Error, PixelLayout, RateControl, Result, StreamParams};
use anl_ffmpeg_sys as ff;
use std::ffi::{c_void, CString};
use std::ptr;
use std::sync::OnceLock;

const NVIDIA: u32 = 0x10DE;

/// The render node VA-API encodes on: `ANL_VAAPI_DEVICE` if set, else the first card that
/// is not NVIDIA's (its own driver has no VA-API encoder).
pub fn vaapi_device() -> Option<String> {
    static DEV: OnceLock<Option<String>> = OnceLock::new();
    DEV.get_or_init(|| {
        if let Ok(d) = std::env::var("ANL_VAAPI_DEVICE") {
            return (!d.is_empty()).then_some(d);
        }
        anl_gpu::cards()
            .into_iter()
            .filter(|c| c.vendor_id != NVIDIA)
            .find_map(|c| c.render_node)
            .map(|p| p.display().to_string())
    })
    .clone()
}

/// The vendor id of the card `vaapi_device()` belongs to (0 if there is none).
pub fn vaapi_vendor() -> u32 {
    let Some(dev) = vaapi_device() else { return 0 };
    anl_gpu::cards()
        .into_iter()
        .find(|c| c.render_node.as_ref().is_some_and(|n| n.display().to_string() == dev))
        .map(|c| c.vendor_id)
        // Set by hand (tests, unusual machines): any non-NVIDIA id means VA-API.
        .unwrap_or(0x1002)
}

unsafe fn open_vaapi_device() -> Option<*mut ff::AVBufferRef> {
    let dev = CString::new(vaapi_device()?).ok()?;
    let mut hw = ptr::null_mut();
    let r = ff::av_hwdevice_ctx_create(&mut hw, ff::AV_HWDEVICE_TYPE_VAAPI, dev.as_ptr(), ptr::null_mut(), 0);
    (r >= 0 && !hw.is_null()).then_some(hw)
}

unsafe fn vaapi_frames(device: *mut ff::AVBufferRef, width: u32, height: u32) -> Result<*mut ff::AVBufferRef> {
    let mut frames = ff::av_hwframe_ctx_alloc(device);
    if frames.is_null() {
        return Err(Error::msg("av_hwframe_ctx_alloc(VAAPI) failed"));
    }
    let fc = (*frames).data as *mut ff::AVHWFramesContext;
    (*fc).format = ff::AV_PIX_FMT_VAAPI as _;
    (*fc).sw_format = ff::AV_PIX_FMT_NV12 as _;
    (*fc).width = width as i32;
    (*fc).height = height as i32;
    // Surfaces are made as needed, so a slow moment never runs out of them.
    (*fc).initial_pool_size = 0;
    let r = ff::av_hwframe_ctx_init(frames);
    if r < 0 {
        ff::av_buffer_unref(&mut frames);
        return Err(ffe("av_hwframe_ctx_init(VAAPI)", r));
    }
    Ok(frames)
}

/// True if `name` (h264_vaapi, ...) opens on this machine's VA-API card.
pub(crate) fn probe_vaapi(name: &str) -> bool {
    unsafe {
        ff::av_log_set_level(ff::AV_LOG_QUIET as i32);
        let ok = (|| {
            let cname = CString::new(name).ok()?;
            let codec = ff::avcodec_find_encoder_by_name(cname.as_ptr());
            if codec.is_null() {
                return None;
            }
            let mut device = open_vaapi_device()?;
            let mut frames = match vaapi_frames(device, 1280, 720) {
                Ok(f) => f,
                Err(_) => {
                    ff::av_buffer_unref(&mut device);
                    return None;
                }
            };
            let mut ctx = ff::avcodec_alloc_context3(codec);
            (*ctx).width = 1280;
            (*ctx).height = 720;
            (*ctx).time_base = ff::rational(1, 60);
            (*ctx).framerate = ff::rational(60, 1);
            (*ctx).pix_fmt = ff::AV_PIX_FMT_VAAPI as _;
            (*ctx).hw_frames_ctx = ff::av_buffer_ref(frames);
            let opened = ff::avcodec_open2(ctx, codec, ptr::null_mut()) >= 0;
            ff::avcodec_free_context(&mut ctx);
            ff::av_buffer_unref(&mut frames);
            ff::av_buffer_unref(&mut device);
            opened.then_some(())
        })()
        .is_some();
        ff::av_log_set_level(ff::AV_LOG_WARNING as i32);
        ok
    }
}

fn layout_format(l: PixelLayout) -> ff::AVPixelFormat {
    match l {
        PixelLayout::Bgrx => ff::AV_PIX_FMT_BGR0,
        PixelLayout::Rgbx => ff::AV_PIX_FMT_RGB0,
        PixelLayout::Bgra => ff::AV_PIX_FMT_BGRA,
        PixelLayout::Rgba => ff::AV_PIX_FMT_RGBA,
    }
}

/// Where a `w`x`h` picture goes inside a `ow`x`oh` video without changing its shape:
/// (x, y, width, height), all even so the half-size colour planes line up.
pub(crate) fn fit(w: u32, h: u32, ow: u32, oh: u32) -> (u32, u32, u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0, ow, oh);
    }
    let (fw, fh) = if w as u64 * oh as u64 > h as u64 * ow as u64 {
        (ow, (ow as u64 * h as u64 / w as u64) as u32)
    } else {
        (((oh as u64 * w as u64) / h as u64) as u32, oh)
    };
    let even = |v: u32, max: u32| (v.max(2) & !1).min(max & !1);
    let (fw, fh) = (even(fw, ow), even(fh, oh));
    // Within 2 pixels of the whole frame: fill it rather than leave a hairline.
    let (fw, fh) = if ow - fw <= 2 && oh - fh <= 2 { (ow, oh) } else { (fw, fh) };
    (((ow - fw) / 2) & !1, ((oh - fh) / 2) & !1, fw, fh)
}

unsafe extern "C" fn keep_buffer(_opaque: *mut c_void, _data: *mut u8) {}

/// libswscale set up for one source shape and one destination shape.
struct Scaler {
    ctx: *mut ff::SwsContext,
    key: (u32, u32, ff::AVPixelFormat, u32, u32),
    src: *mut ff::AVFrame,
    view: *mut ff::AVFrame,
}

impl Scaler {
    fn new() -> Self {
        unsafe { Self { ctx: ptr::null_mut(), key: (0, 0, 0, 0, 0), src: ff::av_frame_alloc(), view: ff::av_frame_alloc() } }
    }

    unsafe fn ensure(&mut self, src_w: u32, src_h: u32, src_fmt: ff::AVPixelFormat, dst_w: u32, dst_h: u32, dst_fmt: ff::AVPixelFormat) -> Result<()> {
        let key = (src_w, src_h, src_fmt, dst_w, dst_h);
        if key == self.key && !self.ctx.is_null() {
            return Ok(());
        }
        if !self.ctx.is_null() {
            ff::sws_freeContext(self.ctx);
            self.ctx = ptr::null_mut();
        }
        let ctx = ff::sws_alloc_context();
        if ctx.is_null() {
            return Err(Error::msg("sws_alloc_context failed"));
        }
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        (*ctx).src_w = src_w as i32;
        (*ctx).src_h = src_h as i32;
        (*ctx).src_format = src_fmt as i32;
        (*ctx).src_range = 1;
        (*ctx).dst_w = dst_w as i32;
        (*ctx).dst_h = dst_h as i32;
        (*ctx).dst_format = dst_fmt as i32;
        (*ctx).dst_range = 0;
        (*ctx).flags = ff::SWS_BILINEAR as _;
        // A game keeps most of the processor; a few threads keep the conversion short.
        (*ctx).threads = (cores / 4).clamp(1, 3) as i32;
        let r = ff::sws_init_context(ctx, ptr::null_mut(), ptr::null_mut());
        if r < 0 {
            let mut c = ctx;
            ff::sws_free_context(&mut c);
            return Err(ffe("sws_init_context", r));
        }
        let bt709 = ff::sws_getCoefficients(ff::SWS_CS_ITU709 as i32);
        ff::sws_setColorspaceDetails(ctx, bt709, 1, bt709, 0, 0, 1 << 16, 1 << 16);
        self.ctx = ctx;
        self.key = key;
        Ok(())
    }

    /// Converts `pic` into the (x, y, w, h) part of `dst`.
    unsafe fn run(&mut self, pic: &CpuFrame, dst: *mut ff::AVFrame, rect: (u32, u32, u32, u32), dst_fmt: ff::AVPixelFormat) -> Result<()> {
        let src_fmt = layout_format(pic.layout);
        self.ensure(pic.width, pic.height, src_fmt, rect.2, rect.3, dst_fmt)?;

        // The capture buffer stays the caller's: a reference that frees nothing.
        let size = pic.stride * (pic.height as usize - 1) + pic.width as usize * 4;
        let buf = ff::av_buffer_create(pic.data.as_ptr() as *mut u8, size, Some(keep_buffer), ptr::null_mut(), ff::AV_BUFFER_FLAG_READONLY as i32);
        if buf.is_null() {
            return Err(Error::msg("av_buffer_create failed"));
        }
        let s = self.src;
        ff::av_frame_unref(s);
        (*s).buf[0] = buf;
        (*s).data[0] = pic.data.as_ptr() as *mut u8;
        (*s).linesize[0] = pic.stride as i32;
        (*s).width = pic.width as i32;
        (*s).height = pic.height as i32;
        (*s).format = src_fmt as i32;

        let v = self.view;
        ff::av_frame_unref(v);
        let r = ff::av_frame_ref(v, dst);
        if r < 0 {
            ff::av_frame_unref(s);
            return Err(ffe("av_frame_ref", r));
        }
        let (x, y) = (rect.0 as isize, rect.1 as isize);
        if dst_fmt == ff::AV_PIX_FMT_NV12 {
            (*v).data[0] = (*v).data[0].offset(y * (*v).linesize[0] as isize + x);
            (*v).data[1] = (*v).data[1].offset(y / 2 * (*v).linesize[1] as isize + x);
        } else {
            (*v).data[0] = (*v).data[0].offset(y * (*v).linesize[0] as isize + x);
            (*v).data[1] = (*v).data[1].offset(y / 2 * (*v).linesize[1] as isize + x / 2);
            (*v).data[2] = (*v).data[2].offset(y / 2 * (*v).linesize[2] as isize + x / 2);
        }
        (*v).width = rect.2 as i32;
        (*v).height = rect.3 as i32;

        let r = ff::sws_scale_frame(self.ctx, v, s);
        ff::av_frame_unref(v);
        ff::av_frame_unref(s);
        if r < 0 {
            return Err(ffe("sws_scale_frame", r));
        }
        Ok(())
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                ff::sws_freeContext(self.ctx);
            }
            ff::av_frame_free(&mut self.src);
            ff::av_frame_free(&mut self.view);
        }
    }
}

/// Paints a whole frame black (limited-range YUV).
unsafe fn fill_black(f: *mut ff::AVFrame, fmt: ff::AVPixelFormat) {
    let (w, h) = ((*f).width as usize, (*f).height as usize);
    let planes: &[(usize, usize, u8)] = if fmt == ff::AV_PIX_FMT_NV12 {
        &[(w, h, 16), (w, h / 2, 128)]
    } else {
        &[(w, h, 16), (w / 2, h / 2, 128), (w / 2, h / 2, 128)]
    };
    for (i, &(pw, ph, value)) in planes.iter().enumerate() {
        for row in 0..ph {
            ptr::write_bytes((*f).data[i].add(row * (*f).linesize[i] as usize), value, pw);
        }
    }
}

pub struct VideoEncoder {
    ctx: *mut ff::AVCodecContext,
    hw_device: *mut ff::AVBufferRef,
    hw_frames: *mut ff::AVBufferRef,
    pkt: *mut ff::AVPacket,
    input_fmt: ff::AVPixelFormat,
    /// Pictures in memory, in `input_fmt`; one is written while the encoder may still read another.
    frames: Vec<*mut ff::AVFrame>,
    /// Index into `frames` of the newest picture.
    current: Option<usize>,
    /// VA-API: the newest picture on the card, sent again while nothing changes.
    uploaded: *mut ff::AVFrame,

    scaler: Scaler,
    pub choice: EncoderChoice,
    pub params: StreamParams,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

unsafe impl Send for VideoEncoder {}

impl VideoEncoder {
    pub fn new(choice: EncoderChoice, width: u32, height: u32, fps: u32, rc: RateControl, force_short_gop: bool) -> Result<Self> {
        unsafe {
            let cname = CString::new(choice.name).unwrap();
            let codec = ff::avcodec_find_encoder_by_name(cname.as_ptr());
            if codec.is_null() {
                return Err(Error::Ffmpeg(format!("encoder {} not found in this FFmpeg build", choice.name)));
            }
            let (mut hw_device, mut hw_frames) = (ptr::null_mut(), ptr::null_mut());
            if choice.backend == Backend::Vaapi {
                hw_device = open_vaapi_device().ok_or_else(|| Error::msg("the VA-API device could not be opened"))?;
                hw_frames = match vaapi_frames(hw_device, width, height) {
                    Ok(f) => f,
                    Err(e) => {
                        ff::av_buffer_unref(&mut hw_device);
                        return Err(e);
                    }
                };
            }
            let input_fmt = if choice.backend == Backend::Software { ff::AV_PIX_FMT_YUV420P } else { ff::AV_PIX_FMT_NV12 };

            let mut ctx = base_context(codec, choice, width, height, fps, rc, force_short_gop);
            if choice.backend == Backend::Vaapi {
                (*ctx).pix_fmt = ff::AV_PIX_FMT_VAAPI as _;
                (*ctx).hw_frames_ctx = ff::av_buffer_ref(hw_frames);
            } else {
                (*ctx).pix_fmt = input_fmt as _;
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
            Ok(Self {
                ctx,
                hw_device,
                hw_frames,
                pkt: ff::av_packet_alloc(),
                input_fmt,
                frames: Vec::new(),
                current: None,
                uploaded: ptr::null_mut(),

                scaler: Scaler::new(),
                choice,
                params,
                width,
                height,
                fps,
            })
        }
    }

    /// A picture buffer nobody else reads any more.
    unsafe fn free_frame(&mut self) -> Result<usize> {
        if let Some(i) = self.frames.iter().position(|&f| ff::av_frame_is_writable(f) != 0) {
            return Ok(i);
        }
        if self.frames.len() >= 6 {
            return Err(Error::msg("the encoder holds on to every picture buffer"));
        }
        let mut f = ff::av_frame_alloc();
        (*f).width = self.width as i32;
        (*f).height = self.height as i32;
        (*f).format = self.input_fmt as i32;
        let r = ff::av_frame_get_buffer(f, 0);
        if r < 0 {
            ff::av_frame_free(&mut f);
            return Err(ffe("av_frame_get_buffer(video)", r));
        }
        fill_black(f, self.input_fmt);
        self.frames.push(f);
        Ok(self.frames.len() - 1)
    }

    /// Takes a new picture; `encode` sends the newest one until the next call.
    pub fn convert(&mut self, pic: &CpuFrame) -> Result<()> {
        if !pic.is_complete() {
            return Err(Error::msg(format!("incomplete picture {}x{} stride {} ({} bytes)", pic.width, pic.height, pic.stride, pic.data.len())));
        }
        unsafe {
            let idx = self.free_frame()?;
            let f = self.frames[idx];
            let rect = fit(pic.width, pic.height, self.width, self.height);
            if rect != (0, 0, self.width, self.height) {
                // The bars around a picture of another shape.
                fill_black(f, self.input_fmt);
            }
            self.scaler.run(pic, f, rect, self.input_fmt)?;
            self.current = Some(idx);
            if !self.uploaded.is_null() {
                ff::av_frame_free(&mut self.uploaded);
            }
        }
        Ok(())
    }

    /// Sends the newest picture with timestamp `pts_90k` (1/90000 s).
    pub fn encode(&mut self, pts_90k: i64, force_keyframe: bool, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        let Some(idx) = self.current else { return Ok(()) };
        unsafe {
            let r = if self.choice.backend == Backend::Vaapi {
                if self.uploaded.is_null() {
                    let mut hw = ff::av_frame_alloc();
                    let r = ff::av_hwframe_get_buffer(self.hw_frames, hw, 0);
                    if r < 0 {
                        ff::av_frame_free(&mut hw);
                        return Err(ffe("av_hwframe_get_buffer(VAAPI)", r));
                    }
                    let r = ff::av_hwframe_transfer_data(hw, self.frames[idx], 0);
                    if r < 0 {
                        ff::av_frame_free(&mut hw);
                        return Err(ffe("av_hwframe_transfer_data(VAAPI)", r));
                    }
                    self.uploaded = hw;
                }
                let mut f = ff::av_frame_clone(self.uploaded);
                if f.is_null() {
                    return Err(Error::msg("av_frame_clone failed"));
                }
                stamp_frame(f, pts_90k, force_keyframe);
                let r = ff::avcodec_send_frame(self.ctx, f);
                ff::av_frame_free(&mut f);
                r
            } else {
                let f = self.frames[idx];
                stamp_frame(f, pts_90k, force_keyframe);
                ff::avcodec_send_frame(self.ctx, f)
            };
            if r < 0 && r != ff::AVERROR_EAGAIN {
                return Err(ffe("avcodec_send_frame", r));
            }
            drain_video(self.ctx, self.pkt, self.fps, sink)
        }
    }

    pub fn flush(&mut self, sink: &mut dyn FnMut(EncodedPacket)) -> Result<()> {
        unsafe {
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
            if !self.uploaded.is_null() {
                ff::av_frame_free(&mut self.uploaded);
            }
            for f in &mut self.frames {
                ff::av_frame_free(f);
            }
            ff::av_packet_free(&mut self.pkt);
            ff::avcodec_free_context(&mut self.ctx);
            ff::av_buffer_unref(&mut self.hw_frames);
            ff::av_buffer_unref(&mut self.hw_device);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_shape_fills_the_frame() {
        assert_eq!(fit(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(fit(2560, 1440, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(fit(1366, 768, 1366, 768), (0, 0, 1366, 768));
    }

    #[test]
    fn other_shapes_get_even_black_bars() {
        // A 4:3 window in a 16:9 video: bars left and right.
        let (x, y, w, h) = fit(1024, 768, 1920, 1080);
        assert_eq!((y, h), (0, 1080));
        assert_eq!(w, 1440);
        assert_eq!(x, 240);
        // A tall window: bars above and below.
        let (x, y, w, h) = fit(1920, 1200, 1920, 1080);
        assert_eq!((x, y), (((1920 - w) / 2) & !1, 0));
        assert_eq!(h, 1080);
        assert!(w % 2 == 0 && x % 2 == 0);
        let (x, y, w, h) = fit(1000, 1000, 1280, 720);
        assert_eq!((w, h), (720, 720));
        assert!(x % 2 == 0 && y % 2 == 0);
    }

    fn pattern(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                // Left half pure red, right half pure blue (BGRx).
                if x < w / 2 {
                    v[i + 2] = 255;
                } else {
                    v[i] = 255;
                }
            }
        }
        v
    }

    /// Encode a red/blue picture with the processor encoder, decode it and check the colours.
    #[test]
    fn software_encoder_keeps_colours() {
        let Some(choice) = crate::software_encoder() else {
            eprintln!("no software encoder in this FFmpeg build; skipped");
            return;
        };
        let (w, h) = (320u32, 240u32);
        let rc = RateControl { cq: 18, maxrate_kbps: 8000, quality_tier: 2, gop_secs: 2 };
        let mut enc = VideoEncoder::new(choice, w, h, 30, rc, true).unwrap();
        let data = pattern(w, h);
        let pic = CpuFrame { data: &data, stride: (w * 4) as usize, width: w, height: h, layout: PixelLayout::Bgrx };
        enc.convert(&pic).unwrap();
        let mut packets = Vec::new();
        for i in 0..5 {
            enc.encode(i * 3000, i == 0, &mut |p| packets.push(p)).unwrap();
        }
        enc.flush(&mut |p| packets.push(p)).unwrap();
        assert!(!packets.is_empty());
        let (y_left, y_right) = unsafe { decode_luma(&enc.params.extradata, &packets, w as usize, h as usize) };
        // BT.709 limited range: red Y ~ 63, blue Y ~ 32.
        assert!((55..=71).contains(&y_left), "red luma {y_left}");
        assert!((26..=40).contains(&y_right), "blue luma {y_right}");
    }

    unsafe fn decode_luma(extradata: &[u8], packets: &[EncodedPacket], w: usize, h: usize) -> (i32, i32) {
        let codec = ff::avcodec_find_decoder(ff::AV_CODEC_ID_H264);
        assert!(!codec.is_null());
        let mut ctx = ff::avcodec_alloc_context3(codec);
        if !extradata.is_empty() {
            (*ctx).extradata = ff::av_mallocz(extradata.len() + 64) as *mut u8;
            ptr::copy_nonoverlapping(extradata.as_ptr(), (*ctx).extradata, extradata.len());
            (*ctx).extradata_size = extradata.len() as i32;
        }
        assert!(ff::avcodec_open2(ctx, codec, ptr::null_mut()) >= 0);
        let mut pkt = ff::av_packet_alloc();
        let mut frame = ff::av_frame_alloc();
        let mut result = None;
        for p in packets.iter().map(Some).chain(std::iter::once(None)) {
            match p {
                Some(p) => {
                    ff::av_new_packet(pkt, p.data.len() as i32);
                    ptr::copy_nonoverlapping(p.data.as_ptr(), (*pkt).data, p.data.len());
                    ff::avcodec_send_packet(ctx, pkt);
                    ff::av_packet_unref(pkt);
                }
                None => {
                    ff::avcodec_send_packet(ctx, ptr::null());
                }
            }
            while ff::avcodec_receive_frame(ctx, frame) >= 0 {
                let row = (*frame).data[0].add((h / 2) * (*frame).linesize[0] as usize);
                result = Some((*row.add(w / 4) as i32, *row.add(w * 3 / 4) as i32));
                ff::av_frame_unref(frame);
            }
        }
        ff::av_frame_free(&mut frame);
        ff::av_packet_free(&mut pkt);
        ff::avcodec_free_context(&mut ctx);
        result.expect("no decoded frame")
    }
}
