//! Pictures out of a video: the frame at any moment, cropped, scaled and saved as JPEG.

use crate::media::{cpath, ffe, CodecCtx, FrameGuard, InFmt, PktGuard};
use anl_core::i18n::{tr, Text};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use std::path::Path;
use std::ptr;

/// Two moments closer than this are the same one.
const EPS: f64 = 0.002;

/// The video track of a file, readable at any moment.
pub(crate) struct VideoSource {
    fmt: InFmt,
    dec: CodecCtx,
    idx: i32,
    tb: f64,
    pkt: PktGuard,
    cur: FrameGuard,
    cur_t: Option<f64>,
    next: FrameGuard,
    next_t: Option<f64>,
    drained: bool,
    /// Where the last jump went.
    sought: f64,
    keys_only: bool,
    pub(crate) fps: i32,
}

// Used by one thread at a time.
unsafe impl Send for VideoSource {}

impl VideoSource {
    /// `keys_only`: only complete pictures (one every two seconds in our recordings), much faster.
    pub(crate) fn open(path: &Path, keys_only: bool) -> Result<Self> {
        let cp = cpath(path)?;
        unsafe {
            let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
            let r = ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 || raw.is_null() {
                return Err(ffe("open video", r));
            }
            let fmt = InFmt(raw);
            let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());
            let mut idx = -1;
            for i in 0..(*fmt.0).nb_streams as usize {
                let st = *(*fmt.0).streams.add(i);
                if idx < 0 && (*(*st).codecpar).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ {
                    idx = i as i32;
                } else {
                    (*st).discard = ff::AVDISCARD_ALL as _;
                }
            }
            if idx < 0 {
                return Err(Error::msg(tr(Text::NoVideoInFile)));
            }
            let st = *(*fmt.0).streams.add(idx as usize);
            let par = (*st).codecpar;
            let codec = ff::avcodec_find_decoder((*par).codec_id);
            if codec.is_null() {
                return Err(Error::msg("no decoder for this video"));
            }
            let dec = CodecCtx(ff::avcodec_alloc_context3(codec));
            ff::avcodec_parameters_to_context(dec.0, par);
            (*dec.0).pkt_timebase = (*st).time_base;
            (*dec.0).thread_count = if keys_only { 1 } else { 0 };
            if keys_only {
                (*dec.0).skip_frame = ff::AVDISCARD_NONKEY as _;
            }
            let r = ff::avcodec_open2(dec.0, codec, ptr::null_mut());
            if r < 0 {
                return Err(ffe("open video decoder", r));
            }
            let rate = (*st).avg_frame_rate;
            let fps = if rate.num > 0 && rate.den > 0 { (rate.num as f64 / rate.den as f64).round() as i32 } else { 60 };
            let tb = (*st).time_base;
            Ok(Self {
                idx,
                tb: tb.num as f64 / tb.den.max(1) as f64,
                pkt: PktGuard(ff::av_packet_alloc()),
                cur: FrameGuard(ff::av_frame_alloc()),
                cur_t: None,
                next: FrameGuard(ff::av_frame_alloc()),
                next_t: None,
                drained: false,
                sought: f64::MAX,
                keys_only,
                fps: fps.clamp(15, 120),
                fmt,
                dec,
            })
        }
    }

    unsafe fn seek(&mut self, t: f64) {
        let ts = (t.max(0.0) / self.tb) as i64;
        if ff::av_seek_frame(self.fmt.0, self.idx, ts, ff::AVSEEK_FLAG_BACKWARD as i32) < 0 {
            let _ = ff::av_seek_frame(self.fmt.0, self.idx, 0, ff::AVSEEK_FLAG_BACKWARD as i32);
        }
        ff::avcodec_flush_buffers(self.dec.0);
        self.cur_t = None;
        self.next_t = None;
        self.drained = false;
        self.sought = t;
    }

    /// Decodes the following picture into `next`.
    unsafe fn advance(&mut self) -> bool {
        loop {
            let r = ff::avcodec_receive_frame(self.dec.0, self.next.0);
            if r == 0 {
                let f = self.next.0;
                let pts = if (*f).best_effort_timestamp != ff::NOPTS { (*f).best_effort_timestamp } else { (*f).pts };
                self.next_t = Some(if pts == ff::NOPTS { self.cur_t.unwrap_or(0.0) } else { pts as f64 * self.tb });
                return true;
            }
            if self.drained {
                self.next_t = None;
                return false;
            }
            if ff::av_read_frame(self.fmt.0, self.pkt.0) < 0 {
                self.drained = true;
                let _ = ff::avcodec_send_packet(self.dec.0, ptr::null());
                continue;
            }
            let key = (*self.pkt.0).flags & ff::AV_PKT_FLAG_KEY as i32 != 0;
            if (*self.pkt.0).stream_index == self.idx && (key || !self.keys_only) {
                let _ = ff::avcodec_send_packet(self.dec.0, self.pkt.0);
                if self.keys_only {
                    // One complete picture needs nothing after it: do not wait for more input.
                    self.drained = true;
                    let _ = ff::avcodec_send_packet(self.dec.0, ptr::null());
                }
            }
            ff::av_packet_unref(self.pkt.0);
        }
    }

    /// Which picture `frame_at` gave last.
    pub(crate) fn shown(&self) -> f64 {
        self.cur_t.or(self.next_t).unwrap_or(-1.0)
    }

    /// The file has nothing more to show at `t`.
    pub(crate) fn over(&self, t: f64) -> bool {
        self.drained && self.next_t.is_none() && self.cur_t.is_none_or(|c| t > c + 0.5)
    }

    /// The picture shown at `t` seconds. Going forward is cheap, everything else jumps to the
    /// complete picture before `t` and decodes from there.
    pub(crate) unsafe fn frame_at(&mut self, t: f64) -> Option<*const ff::AVFrame> {
        if self.keys_only {
            self.seek(t);
            return if self.advance() { Some(self.next.0) } else { None };
        }
        let from = self.cur_t.unwrap_or(self.sought);
        // After its last picture a video keeps showing that one.
        let at_end = self.drained && self.next_t.is_none() && self.cur_t.is_some();
        let near = t + EPS >= from && (t - from < 2.0 || at_end);
        if !near {
            self.seek(t);
        }
        while self.next_t.is_none_or(|n| n <= t + EPS) {
            if self.next_t.is_some() {
                std::mem::swap(&mut self.cur, &mut self.next);
                self.cur_t = self.next_t.take();
            }
            if !self.advance() {
                break;
            }
        }
        if self.cur_t.is_some() {
            Some(self.cur.0)
        } else if self.next_t.is_some() {
            // Before the first picture of the file.
            Some(self.next.0)
        } else {
            None
        }
    }
}

// ─────────────────────────── Scaling ───────────────────────────

/// Part of a picture, in whole even pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// The weights with which the pixels of one line become fewer or more pixels.
struct Axis {
    taps: usize,
    first: Vec<usize>,
    weights: Vec<i16>,
}

impl Axis {
    fn new(from: usize, len: usize, out: usize) -> Self {
        let ratio = len as f64 / out as f64;
        let reach = ratio.max(1.0);
        let taps = ((reach * 2.0).ceil() as usize + 1).min(len);
        let (mut first, mut weights) = (Vec::with_capacity(out), Vec::with_capacity(out * taps));
        for i in 0..out {
            let center = (i as f64 + 0.5) * ratio - 0.5;
            let lo = (center - reach).floor() as i64 + 1;
            let start = lo.clamp(0, (len - taps) as i64);
            let mut w = vec![0.0f64; taps];
            for j in lo..=(center + reach).ceil() as i64 {
                let v = 1.0 - ((j as f64 - center) / reach).abs();
                if v > 0.0 {
                    // Pixels beyond the edge repeat the edge.
                    let at = j.clamp(0, len as i64 - 1) - start;
                    w[at.clamp(0, taps as i64 - 1) as usize] += v;
                }
            }
            let sum: f64 = w.iter().sum();
            let mut whole: Vec<i32> = w.iter().map(|v| (v / sum * 16384.0).round() as i32).collect();
            let off = 16384 - whole.iter().sum::<i32>();
            if let Some(big) = whole.iter_mut().max() {
                *big += off;
            }
            first.push(from + start as usize);
            weights.extend(whole.iter().map(|v| *v as i16));
        }
        Self { taps, first, weights }
    }
}

/// One plane of a picture; `step` is 2 for the shared colour plane of NV12.
#[derive(Clone, Copy)]
struct Plane {
    data: *const u8,
    stride: usize,
    step: usize,
}

unsafe impl Send for Plane {}
unsafe impl Sync for Plane {}

/// Some lines of one plane of the finished picture.
struct Band<'a> {
    src: Plane,
    x: &'a Axis,
    y: &'a Axis,
    /// Which line of the finished plane the first one is.
    row: usize,
    out: &'a mut [u8],
    stride: usize,
    w: usize,
}

impl Band<'_> {
    fn draw(self) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            return unsafe { self.draw_avx2() };
        }
        self.draw_any();
    }

    /// The same code, made for processors that work on more numbers at once.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn draw_avx2(self) {
        self.draw_any();
    }

    /// Blends whole lines first and the pixels within the blended line after that.
    #[inline(always)]
    fn draw_any(self) {
        let (ax, ay) = (self.x, self.y);
        let from = ax.first[0];
        let len = ax.first[self.w - 1] + ax.taps - from;
        let mut sum = vec![0i32; len];
        let mut mid = vec![0i16; len];
        for (n, line) in self.out.chunks_mut(self.stride).enumerate() {
            let row = self.row + n;
            sum.fill(1 << 6);
            for (k, wy) in ay.weights[row * ay.taps..(row + 1) * ay.taps].iter().enumerate() {
                if *wy == 0 {
                    continue;
                }
                let wy = *wy as i32;
                let step = self.src.step;
                let px = unsafe {
                    let at = (ay.first[row] + k) * self.src.stride + from * step;
                    std::slice::from_raw_parts(self.src.data.add(at), (len - 1) * step + 1)
                };
                if step == 1 {
                    for (s, p) in sum.iter_mut().zip(px) {
                        *s += *p as i32 * wy;
                    }
                } else {
                    for (s, p) in sum.iter_mut().zip(px.chunks(2)) {
                        *s += p[0] as i32 * wy;
                    }
                }
            }
            for (m, s) in mid.iter_mut().zip(&sum) {
                *m = (*s >> 7) as i16;
            }
            let line = &mut line[..self.w];
            match ax.taps {
                3 => across::<3>(&mid, ax, line),
                4 => across::<4>(&mid, ax, line),
                taps => {
                    for ((out, first), ws) in line.iter_mut().zip(&ax.first).zip(ax.weights.chunks_exact(taps)) {
                        let px = &mid[first - from..first - from + taps];
                        let v: i32 = px.iter().zip(ws).map(|(p, w)| *p as i32 * *w as i32).sum();
                        *out = ((v + (1 << 20)) >> 21).clamp(0, 255) as u8;
                    }
                }
            }
        }
    }
}

#[inline(always)]
fn across<const N: usize>(mid: &[i16], ax: &Axis, line: &mut [u8]) {
    let from = ax.first[0];
    for ((out, first), ws) in line.iter_mut().zip(&ax.first).zip(ax.weights.chunks_exact(N)) {
        let px = &mid[first - from..first - from + N];
        let mut v = 1 << 20;
        for i in 0..N {
            v += px[i] as i32 * ws[i] as i32;
        }
        *out = (v >> 21).clamp(0, 255) as u8;
    }
}

/// Draws part of a decoded picture into part of a YUV420P one.
pub(crate) struct Scaler {
    pub(crate) from: Rect,
    pub(crate) to: Rect,
    y: (Axis, Axis),
    c: (Axis, Axis),
}

impl Scaler {
    pub(crate) fn new(from: Rect, to: Rect) -> Self {
        Self {
            y: (Axis::new(from.x, from.w, to.w), Axis::new(from.y, from.h, to.h)),
            c: (Axis::new(from.x / 2, from.w / 2, to.w / 2), Axis::new(from.y / 2, from.h / 2, to.h / 2)),
            from,
            to,
        }
    }

    pub(crate) unsafe fn draw(&self, src: *const ff::AVFrame, dst: *mut ff::AVFrame) -> Result<()> {
        let nv12 = (*src).format == ff::AV_PIX_FMT_NV12 as i32;
        let planar = (*src).format == ff::AV_PIX_FMT_YUV420P as i32 || (*src).format == ff::AV_PIX_FMT_YUVJ420P as i32;
        if !nv12 && !planar {
            return Err(Error::msg("unsupported picture format"));
        }
        let line = |i: usize| (*src).linesize[i] as usize;
        let planes = [
            Plane { data: (*src).data[0], stride: line(0), step: 1 },
            if nv12 {
                Plane { data: (*src).data[1], stride: line(1), step: 2 }
            } else {
                Plane { data: (*src).data[1], stride: line(1), step: 1 }
            },
            if nv12 {
                Plane { data: (*src).data[1].add(1), stride: line(1), step: 2 }
            } else {
                Plane { data: (*src).data[2], stride: line(2), step: 1 }
            },
        ];
        let threads = if self.to.w * self.to.h < 60_000 {
            1
        } else {
            std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4)
        };
        let mut bands: Vec<Vec<Band>> = (0..threads).map(|_| Vec::new()).collect();
        for (i, src) in planes.into_iter().enumerate() {
            let half = if i == 0 { 1 } else { 2 };
            let (w, h) = (self.to.w / half, self.to.h / half);
            let stride = (*dst).linesize[i] as usize;
            let start = (*dst).data[i].add(self.to.y / half * stride + self.to.x / half);
            // The last line ends at the picture's right edge, not at the end of its memory line.
            let out = std::slice::from_raw_parts_mut(start, (h - 1) * stride + w);
            if self.from.w == self.to.w && self.from.h == self.to.h && src.step == 1 {
                for (y, line) in out.chunks_mut(stride).enumerate() {
                    let from = src.data.add((self.from.y / half + y) * src.stride + self.from.x / half);
                    ptr::copy_nonoverlapping(from, line.as_mut_ptr(), w);
                }
                continue;
            }
            let (x, y) = if i == 0 { (&self.y.0, &self.y.1) } else { (&self.c.0, &self.c.1) };
            let rows = h.div_ceil(threads);
            for (n, out) in out.chunks_mut(rows * stride).enumerate() {
                bands[n].push(Band { src, x, y, row: n * rows, out, stride, w });
            }
        }
        std::thread::scope(|s| {
            let mine = bands.pop();
            for part in bands.into_iter().filter(|b| !b.is_empty()) {
                s.spawn(move || part.into_iter().for_each(Band::draw));
            }
            mine.into_iter().flatten().for_each(Band::draw);
        });
        Ok(())
    }
}

/// Where a picture of `w` x `h` goes in one of `out_w` x `out_h`: as large as it fits, centred.
pub(crate) fn fit(w: usize, h: usize, out_w: usize, out_h: usize) -> Rect {
    let (want, have) = (w as f64 / h as f64, out_w as f64 / out_h as f64);
    if (want / have - 1.0).abs() < 0.01 {
        return Rect { x: 0, y: 0, w: out_w, h: out_h };
    }
    let (tw, th) = if want > have {
        (out_w, (out_w as f64 / want).round() as usize)
    } else {
        ((out_h as f64 * want).round() as usize, out_h)
    };
    let (tw, th) = ((tw & !1).max(2), (th & !1).max(2));
    Rect { x: ((out_w - tw) / 2) & !1, y: ((out_h - th) / 2) & !1, w: tw, h: th }
}

/// A blank picture to draw into.
pub(crate) unsafe fn new_frame(w: usize, h: usize, format: i32) -> Result<FrameGuard> {
    let f = FrameGuard(ff::av_frame_alloc());
    (*f.0).format = format;
    (*f.0).width = w as i32;
    (*f.0).height = h as i32;
    let r = ff::av_frame_get_buffer(f.0, 0);
    if r < 0 { Err(ffe("picture memory", r)) } else { Ok(f) }
}

pub(crate) unsafe fn fill_black(f: *mut ff::AVFrame) {
    for i in 0..3 {
        let h = (*f).height as usize / if i == 0 { 1 } else { 2 };
        ptr::write_bytes((*f).data[i], if i == 0 { 16 } else { 128 }, h * (*f).linesize[i] as usize);
    }
}

// ─────────────────────────── JPEG ───────────────────────────

/// A YUV420P picture as JPEG. Video and JPEG describe colours differently; without the
/// conversion a still would look slightly off next to the moving video.
pub(crate) unsafe fn jpeg(src: *const ff::AVFrame, quality: i32) -> Result<Vec<u8>> {
    let (w, h) = ((*src).width as usize, (*src).height as usize);
    let enc = ff::avcodec_find_encoder(ff::AV_CODEC_ID_MJPEG);
    if enc.is_null() {
        return Err(Error::msg("MJPEG encoder not found"));
    }
    let ctx = CodecCtx(ff::avcodec_alloc_context3(enc));
    (*ctx.0).width = w as i32;
    (*ctx.0).height = h as i32;
    (*ctx.0).time_base = ff::rational(1, 25);
    (*ctx.0).pix_fmt = ff::AV_PIX_FMT_YUVJ420P as _;
    (*ctx.0).color_range = ff::AVCOL_RANGE_JPEG as _;
    (*ctx.0).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
    (*ctx.0).global_quality = quality * ff::FF_QP2LAMBDA as i32;
    let r = ff::avcodec_open2(ctx.0, enc, ptr::null_mut());
    if r < 0 {
        return Err(ffe("open MJPEG encoder", r));
    }
    let out = new_frame(w, h, ff::AV_PIX_FMT_YUVJ420P as i32)?;
    (*out.0).quality = quality * ff::FF_QP2LAMBDA as i32;

    let row = |f: *const ff::AVFrame, i: usize, y: usize| (*f).data[i].add(y * (*f).linesize[i] as usize);
    for y in 0..h {
        let (sy, su, sv) = (row(src, 0, y), row(src, 1, (y / 2).min(h / 2 - 1)), row(src, 2, (y / 2).min(h / 2 - 1)));
        let dy = row(out.0, 0, y);
        for x in 0..w {
            let c = (x / 2).min(w / 2 - 1);
            let (u, v) = (*su.add(c) as i32 - 128, *sv.add(c) as i32 - 128);
            // 298/256 = 255/219, 29/256 = 0.1016 * 255/224, 57/256 = 0.1961 * 255/224
            *dy.add(x) = ((298 * (*sy.add(x) as i32 - 16) + 30 * u + 57 * v + 128) >> 8).clamp(0, 255) as u8;
        }
    }
    for y in 0..h / 2 {
        let (su, sv) = (row(src, 1, y), row(src, 2, y));
        let (du, dv) = (row(out.0, 1, y), row(out.0, 2, y));
        for x in 0..w / 2 {
            let (u, v) = (*su.add(x) as i32 - 128, *sv.add(x) as i32 - 128);
            *du.add(x) = (((288 * u - 32 * v + 128) >> 8) + 128).clamp(0, 255) as u8;
            *dv.add(x) = (((-21 * u + 287 * v + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }

    let r = ff::avcodec_send_frame(ctx.0, out.0);
    if r < 0 {
        return Err(ffe("send picture", r));
    }
    let pkt = PktGuard(ff::av_packet_alloc());
    let r = ff::avcodec_receive_packet(ctx.0, pkt.0);
    if r < 0 {
        return Err(ffe("receive JPEG", r));
    }
    Ok(std::slice::from_raw_parts((*pkt.0).data, (*pkt.0).size as usize).to_vec())
}

/// The picture near `t`, `height` pixels high at most, as JPEG.
pub(crate) fn small_jpeg(src: &mut VideoSource, t: f64, height: usize) -> Result<Vec<u8>> {
    unsafe {
        let Some(frame) = src.frame_at(t) else { return Err(Error::msg("no picture at this moment")) };
        let (w, h) = ((*frame).width as usize & !1, (*frame).height as usize & !1);
        if w < 4 || h < 4 {
            return Err(Error::msg("invalid picture size"));
        }
        let th = (height.clamp(16, h.max(16)) & !1).min(h);
        let tw = ((w * th / h) & !1).max(2);
        let out = new_frame(tw, th, ff::AV_PIX_FMT_YUV420P as i32)?;
        Scaler::new(Rect { x: 0, y: 0, w, h }, Rect { x: 0, y: 0, w: tw, h: th }).draw(frame, out.0)?;
        jpeg(out.0, 5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_always_add_up_and_stay_inside() {
        for (from, len, out) in [(0, 1920, 1280), (240, 1440, 1920), (0, 1080, 54), (0, 2, 2), (10, 6, 100), (0, 540, 540)] {
            let a = Axis::new(from, len, out);
            for i in 0..out {
                let w = &a.weights[i * a.taps..(i + 1) * a.taps];
                assert_eq!(w.iter().map(|v| *v as i32).sum::<i32>(), 16384, "{len}->{out} at {i}");
                assert!(a.first[i] >= from && a.first[i] + a.taps <= from + len, "{len}->{out} at {i}");
            }
        }
    }

    #[test]
    fn an_even_grey_stays_the_same_grey() {
        for grey in [0, 90, 255] {
            let src = vec![grey; 128 * 48];
            for (step, w) in [(1, 30), (1, 43), (2, 30), (2, 100)] {
                let (x, y) = (Axis::new(0, 64, w), Axis::new(0, 48, 100));
                let mut out = vec![7u8; 104 * 100];
                let src = Plane { data: src.as_ptr(), stride: 128, step };
                Band { src, x: &x, y: &y, row: 0, out: &mut out, stride: 104, w }.draw();
                assert!(out.chunks(104).all(|l| l[..w].iter().all(|v| *v == grey) && l[w..].iter().all(|v| *v == 7)));
            }
        }
    }

    #[test]
    fn a_slope_stays_a_slope() {
        // Brighter to the right and further down; the other colour in between must not leak in.
        let src: Vec<u8> = (0..128 * 48).map(|i| if i % 2 == 0 { i % 128 + i / 128 } else { 255 } as u8).collect();
        let (x, y) = (Axis::new(0, 64, 40), Axis::new(0, 48, 24));
        let mut out = vec![0u8; 40 * 24];
        let src = Plane { data: src.as_ptr(), stride: 128, step: 2 };
        Band { src, x: &x, y: &y, row: 0, out: &mut out, stride: 40, w: 40 }.draw();
        for (i, v) in out.iter().enumerate() {
            let (px, py) = ((i % 40) as f64, (i / 40) as f64);
            let want = ((px + 0.5) * 1.6 - 0.5) * 2.0 + (py + 0.5) * 2.0 - 0.5;
            let edge = i % 40 == 0 || i % 40 == 39 || i / 40 == 0 || i / 40 == 23;
            assert!((*v as f64 - want).abs() < if edge { 2.0 } else { 0.8 }, "{px} {py}: {v} {want}");
        }
    }

    #[test]
    fn pictures_fit_without_stretching() {
        assert_eq!(fit(1920, 1080, 1280, 720), Rect { x: 0, y: 0, w: 1280, h: 720 });
        assert_eq!(fit(1920, 1080, 1080, 1080), Rect { x: 0, y: 236, w: 1080, h: 608 });
        assert_eq!(fit(608, 1080, 1920, 1080), Rect { x: 656, y: 0, w: 608, h: 1080 });
    }
}
