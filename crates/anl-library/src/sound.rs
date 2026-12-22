//! Sound out of a video: any stretch of any track as 48 kHz stereo, changed in speed without
//! changing the pitch, mixed from separate tracks, and written as AAC.

use crate::media::{cpath, ffe, CodecCtx, FrameGuard, InFmt, PktGuard};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use std::collections::VecDeque;
use std::path::Path;
use std::ptr;

pub(crate) const RATE: i64 = 48_000;
/// Sound kept behind the reading position; changing the speed looks back a little.
const KEEP: i64 = RATE / 2;

/// Appends decoded sound of any layout as stereo.
pub(crate) unsafe fn push_stereo(f: *const ff::AVFrame, l: &mut impl Extend<f32>, r: &mut impl Extend<f32>) {
    let n = (*f).nb_samples.max(0) as usize;
    let ch = (*f).ch_layout.nb_channels.max(1) as usize;
    let second = 1.min(ch - 1);
    let plane = |i: usize| (*f).data[i];
    match (*f).format {
        x if x == ff::AV_SAMPLE_FMT_FLTP as i32 => {
            l.extend(std::slice::from_raw_parts(plane(0) as *const f32, n).iter().copied());
            r.extend(std::slice::from_raw_parts(plane(second) as *const f32, n).iter().copied());
        }
        x if x == ff::AV_SAMPLE_FMT_FLT as i32 => {
            let p = std::slice::from_raw_parts(plane(0) as *const f32, n * ch);
            l.extend(p.chunks(ch).map(|c| c[0]));
            r.extend(p.chunks(ch).map(|c| c[second]));
        }
        x if x == ff::AV_SAMPLE_FMT_S16 as i32 => {
            let p = std::slice::from_raw_parts(plane(0) as *const i16, n * ch);
            l.extend(p.chunks(ch).map(|c| c[0] as f32 / 32768.0));
            r.extend(p.chunks(ch).map(|c| c[second] as f32 / 32768.0));
        }
        x if x == ff::AV_SAMPLE_FMT_S16P as i32 => {
            l.extend(std::slice::from_raw_parts(plane(0) as *const i16, n).iter().map(|v| *v as f32 / 32768.0));
            r.extend(std::slice::from_raw_parts(plane(second) as *const i16, n).iter().map(|v| *v as f32 / 32768.0));
        }
        _ => {}
    }
}

/// One audio track of a file, readable from any moment.
pub(crate) struct TrackReader {
    fmt: InFmt,
    dec: CodecCtx,
    idx: i32,
    tb: f64,
    pkt: PktGuard,
    frame: FrameGuard,
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    /// Position of the first sample held, `None` after a jump.
    at: Option<i64>,
    /// Everything from here to `at` is known to be silent.
    known: i64,
    /// No more packets, and no more samples either.
    drained: bool,
    ended: bool,
}

unsafe impl Send for TrackReader {}

impl TrackReader {
    /// `track`: 0 for the first audio track of the file.
    pub(crate) fn open(path: &Path, track: usize) -> Result<Self> {
        let cp = cpath(path)?;
        unsafe {
            let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
            let r = ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 || raw.is_null() {
                return Err(ffe("open sound", r));
            }
            let fmt = InFmt(raw);
            let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());
            let (mut idx, mut seen) = (-1, 0);
            for i in 0..(*fmt.0).nb_streams as usize {
                let st = *(*fmt.0).streams.add(i);
                let audio = (*(*st).codecpar).codec_type == ff::AVMEDIA_TYPE_AUDIO as _;
                if audio && seen == track {
                    idx = i as i32;
                } else {
                    (*st).discard = ff::AVDISCARD_ALL as _;
                }
                seen += audio as usize;
            }
            if idx < 0 {
                return Err(Error::msg("no such audio track"));
            }
            let st = *(*fmt.0).streams.add(idx as usize);
            let dec = open_decoder((*st).codecpar, (*st).time_base)?;
            let tb = (*st).time_base;
            Ok(Self {
                idx,
                tb: tb.num as f64 / tb.den.max(1) as f64,
                pkt: PktGuard(ff::av_packet_alloc()),
                frame: FrameGuard(ff::av_frame_alloc()),
                left: VecDeque::new(),
                right: VecDeque::new(),
                at: None,
                known: i64::MAX,
                drained: false,
                ended: false,
                fmt,
                dec,
            })
        }
    }

    unsafe fn seek(&mut self, sample: i64) {
        // Opus needs a moment before it sounds right.
        let secs = (sample as f64 / RATE as f64 - 0.1).max(0.0);
        let ts = (secs / self.tb) as i64;
        let _ = ff::av_seek_frame(self.fmt.0, self.idx, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
        ff::avcodec_flush_buffers(self.dec.0);
        self.left.clear();
        self.right.clear();
        self.at = None;
        self.known = sample;
        self.drained = false;
        self.ended = false;
    }

    /// Decodes a little more; false at the end of the file.
    unsafe fn more(&mut self) -> bool {
        loop {
            if ff::avcodec_receive_frame(self.dec.0, self.frame.0) == 0 {
                self.take_frame();
                ff::av_frame_unref(self.frame.0);
                return true;
            }
            if self.drained {
                self.ended = true;
                return false;
            }
            if ff::av_read_frame(self.fmt.0, self.pkt.0) < 0 {
                self.drained = true;
                let _ = ff::avcodec_send_packet(self.dec.0, ptr::null());
                continue;
            }
            if (*self.pkt.0).stream_index == self.idx {
                let _ = ff::avcodec_send_packet(self.dec.0, self.pkt.0);
            }
            ff::av_packet_unref(self.pkt.0);
        }
    }

    unsafe fn take_frame(&mut self) {
        let f = self.frame.0;
        let rate = (*f).sample_rate.max(1) as i64;
        let held = self.left.len() as i64;
        if (*f).pts != ff::NOPTS {
            let starts = ((*f).pts as f64 * self.tb * RATE as f64).round() as i64;
            match self.at {
                None => self.at = Some(starts),
                // A hole in the track is silence (at most a minute, against broken times).
                Some(at) if starts > at + held + 200 => {
                    let hole = (starts - at - held).min(60 * RATE) as usize;
                    self.left.extend(std::iter::repeat_n(0.0, hole));
                    self.right.extend(std::iter::repeat_n(0.0, hole));
                }
                Some(_) => {}
            }
        } else if self.at.is_none() {
            self.at = Some(self.known.max(0));
        }
        if rate == RATE {
            push_stereo(f, &mut self.left, &mut self.right);
            return;
        }
        let (mut l, mut r) = (Vec::new(), Vec::new());
        push_stereo(f, &mut l, &mut r);
        for i in 0..l.len() as i64 * RATE / rate {
            let p = i as f64 * rate as f64 / RATE as f64;
            let (a, k) = (p as usize, p.fract() as f32);
            let b = (a + 1).min(l.len() - 1);
            self.left.push_back(l[a] * (1.0 - k) + l[b] * k);
            self.right.push_back(r[a] * (1.0 - k) + r[b] * k);
        }
    }

    /// Adds the sound from sample `from` on, `gain` times as loud; silence where there is none.
    pub(crate) fn mix_into(&mut self, from: i64, gain: f32, l: &mut [f32], r: &mut [f32]) {
        let to = from + l.len() as i64;
        let held = self.left.len() as i64;
        let first = self.at.map_or(self.known, |a| a.min(self.known));
        let soon = self.ended || self.at.is_none_or(|a| from <= a + held + 2 * RATE);
        unsafe {
            if from < first || !soon {
                self.seek(from);
            }
            while !self.ended && self.at.is_none_or(|a| a + (self.left.len() as i64) < to) {
                self.more();
            }
        }
        let Some(at) = self.at else { return };
        for (i, (l, r)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            let p = from + i as i64 - at;
            if p >= 0 && p < self.left.len() as i64 {
                *l += self.left[p as usize] * gain;
                *r += self.right[p as usize] * gain;
            }
        }
        let old = (from - KEEP - at).clamp(0, self.left.len() as i64);
        if old > 0 {
            self.left.drain(..old as usize);
            self.right.drain(..old as usize);
            self.at = Some(at + old);
            self.known = at + old;
        }
    }
}

pub(crate) unsafe fn open_decoder(par: *const ff::AVCodecParameters, tb: ff::AVRational) -> Result<CodecCtx> {
    let codec = ff::avcodec_find_decoder((*par).codec_id);
    if codec.is_null() {
        return Err(Error::msg("audio decoder not found"));
    }
    let dec = CodecCtx(ff::avcodec_alloc_context3(codec));
    ff::avcodec_parameters_to_context(dec.0, par);
    (*dec.0).pkt_timebase = tb;
    let r = ff::avcodec_open2(dec.0, codec, ptr::null_mut());
    if r < 0 { Err(ffe("open audio decoder", r)) } else { Ok(dec) }
}

// ─────────────────────────── Speed without pitch ───────────────────────────

/// Half a window: pieces of this length are laid over each other.
const HOP: usize = 960;
/// How far a piece may move to continue the sound before it smoothly.
const SEARCH: i64 = 480;

/// Plays sound faster or slower at the same pitch, by joining short pieces where they match.
pub(crate) struct Stretch {
    speed: f64,
    start: i64,
    step: i64,
    /// Where the previous piece would have gone on by itself.
    natural: Option<i64>,
    tail: (Vec<f32>, Vec<f32>),
    pub(crate) ready: (VecDeque<f32>, VecDeque<f32>),
}

impl Stretch {
    pub(crate) fn new(start: i64, speed: f64) -> Self {
        Self {
            speed,
            start,
            step: 0,
            natural: None,
            tail: (vec![0.0; HOP], vec![0.0; HOP]),
            ready: Default::default(),
        }
    }

    /// Makes `HOP` more samples; `read` gives the original sound from any sample on.
    pub(crate) fn next(&mut self, read: &mut dyn FnMut(i64, &mut [f32], &mut [f32])) {
        let ideal = self.start + (self.step as f64 * HOP as f64 * self.speed).round() as i64;
        self.step += 1;
        let mut at = ideal;
        if let Some(natural) = self.natural {
            let span = SEARCH as usize * 2 + HOP;
            let (mut wl, mut wr) = (vec![0.0; HOP], vec![0.0; HOP]);
            read(natural, &mut wl, &mut wr);
            let (mut al, mut ar) = (vec![0.0; span], vec![0.0; span]);
            read(ideal - SEARCH, &mut al, &mut ar);
            let want: Vec<f32> = wl.iter().zip(&wr).step_by(4).map(|(a, b)| a + b).collect();
            let area: Vec<f32> = al.iter().zip(&ar).map(|(a, b)| a + b).collect();
            let score = |shift: usize| {
                let (mut dot, mut power) = (0.0f32, 1e-6f32);
                for (w, a) in want.iter().zip(area[shift..].iter().step_by(4)) {
                    dot += w * a;
                    power += a * a;
                }
                dot / power.sqrt()
            };
            // First every eighth place, then all places around the best of them.
            let best = |places: &mut dyn Iterator<Item = usize>| {
                places.map(|s| (score(s), s)).fold((f32::MIN, SEARCH as usize), |a, b| if b.0 > a.0 { b } else { a }).1
            };
            let last = SEARCH as usize * 2;
            let rough = best(&mut (0..=last).step_by(8));
            let fine = best(&mut (rough.saturating_sub(7)..=(rough + 7).min(last)));
            at = ideal - SEARCH + fine as i64;
        }
        let (mut l, mut r) = (vec![0.0; HOP * 2], vec![0.0; HOP * 2]);
        read(at, &mut l, &mut r);
        let first = self.natural.is_none();
        for i in 0..HOP {
            let k = if first { 1.0 } else { 0.5 - 0.5 * (std::f32::consts::PI * (i as f32 + 0.5) / HOP as f32).cos() };
            self.ready.0.push_back(self.tail.0[i] * (1.0 - k) + l[i] * k);
            self.ready.1.push_back(self.tail.1[i] * (1.0 - k) + r[i] * k);
        }
        self.tail.0.copy_from_slice(&l[HOP..]);
        self.tail.1.copy_from_slice(&r[HOP..]);
        self.natural = Some(at + HOP as i64);
    }
}

// ─────────────────────────── AAC ───────────────────────────

/// Writes stereo sound into an output file as AAC.
pub(crate) struct AacWriter {
    enc: CodecCtx,
    stream: i32,
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    frame: FrameGuard,
    pts: i64,
}

impl AacWriter {
    pub(crate) unsafe fn new(stream: *mut ff::AVStream, rate: i32) -> Result<Self> {
        let codec = ff::avcodec_find_encoder(ff::AV_CODEC_ID_AAC);
        if codec.is_null() {
            return Err(Error::msg("AAC encoder not found"));
        }
        let enc = CodecCtx(ff::avcodec_alloc_context3(codec));
        (*enc.0).sample_rate = rate;
        ff::av_channel_layout_default(&mut (*enc.0).ch_layout, 2);
        (*enc.0).sample_fmt = ff::AV_SAMPLE_FMT_FLTP as _;
        (*enc.0).bit_rate = 160_000;
        (*enc.0).time_base = ff::rational(1, rate);
        (*enc.0).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        let r = ff::avcodec_open2(enc.0, codec, ptr::null_mut());
        if r < 0 {
            return Err(ffe("open AAC encoder", r));
        }
        ff::avcodec_parameters_from_context((*stream).codecpar, enc.0);
        (*stream).time_base = (*enc.0).time_base;

        let frame = FrameGuard(ff::av_frame_alloc());
        (*frame.0).nb_samples = (*enc.0).frame_size.max(1024);
        (*frame.0).format = ff::AV_SAMPLE_FMT_FLTP as _;
        (*frame.0).sample_rate = rate;
        ff::av_channel_layout_copy(&mut (*frame.0).ch_layout, &(*enc.0).ch_layout);
        ff::av_frame_get_buffer(frame.0, 0);
        Ok(Self { enc, stream: (*stream).index, left: VecDeque::new(), right: VecDeque::new(), frame, pts: 0 })
    }

    pub(crate) unsafe fn push_frame(&mut self, f: *const ff::AVFrame) {
        push_stereo(f, &mut self.left, &mut self.right);
    }

    pub(crate) fn push(&mut self, l: &[f32], r: &[f32]) {
        self.left.extend(l);
        self.right.extend(r);
    }

    /// Writes what is there; with `last` also the rest, filled up with silence.
    pub(crate) unsafe fn write(&mut self, out: *mut ff::AVFormatContext, pkt: *mut ff::AVPacket, last: bool) -> Result<()> {
        let size = (*self.enc.0).frame_size.max(1024) as usize;
        if last && !self.left.is_empty() {
            let full = self.left.len().next_multiple_of(size);
            self.left.resize(full, 0.0);
            self.right.resize(full, 0.0);
        }
        while self.left.len() >= size {
            ff::av_frame_make_writable(self.frame.0);
            for (plane, from) in [&mut self.left, &mut self.right].into_iter().enumerate() {
                let to = std::slice::from_raw_parts_mut((*self.frame.0).data[plane] as *mut f32, size);
                for (t, v) in to.iter_mut().zip(from.drain(..size)) {
                    *t = v.clamp(-1.0, 1.0);
                }
            }
            (*self.frame.0).nb_samples = size as i32;
            (*self.frame.0).pts = self.pts;
            self.pts += size as i64;
            if ff::avcodec_send_frame(self.enc.0, self.frame.0) >= 0 {
                self.drain(out, pkt)?;
            }
        }
        if last {
            let _ = ff::avcodec_send_frame(self.enc.0, ptr::null());
            self.drain(out, pkt)?;
        }
        Ok(())
    }

    unsafe fn drain(&mut self, out: *mut ff::AVFormatContext, pkt: *mut ff::AVPacket) -> Result<()> {
        let st = *(*out).streams.add(self.stream as usize);
        while ff::avcodec_receive_packet(self.enc.0, pkt) == 0 {
            ff::av_packet_rescale_ts(pkt, (*self.enc.0).time_base, (*st).time_base);
            (*pkt).stream_index = self.stream;
            let r = ff::av_interleaved_write_frame(out, pkt);
            if r < 0 {
                return Err(ffe("write AAC packet", r));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many times a tone goes up through zero in a second of sound.
    fn pitch(s: &[f32]) -> f64 {
        let ups = s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f64 * RATE as f64 / s.len() as f64
    }

    #[test]
    fn speed_changes_the_length_but_not_the_pitch() {
        for speed in [0.25, 0.5, 1.5, 2.0, 4.0] {
            let mut s = Stretch::new(1000, speed);
            let mut furthest = 0;
            while s.ready.0.len() < RATE as usize {
                s.next(&mut |from, l, r| {
                    furthest = furthest.max(from);
                    for (i, (l, r)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                        let v = ((from + i as i64) as f64 * 440.0 * std::f64::consts::TAU / RATE as f64).sin() * 0.5;
                        *l = v as f32;
                        *r = v as f32;
                    }
                });
            }
            let out: Vec<f32> = s.ready.0.iter().copied().collect();
            assert!((pitch(&out) - 440.0).abs() < 12.0, "{speed}x: {} Hz", pitch(&out));
            assert!((furthest as f64 / RATE as f64 - speed).abs() < 0.12, "{speed}x read {furthest}");
            assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.06), "{speed}x clicks");
        }
    }
}
