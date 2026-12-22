//! Edits: a list of pieces, drawn and mixed at any moment. Stills, the live preview and the
//! finished file all come from here, so what is seen while editing is what gets saved.

use crate::jobs::Job;
use crate::media::{ffe, read_marks, FrameGuard, Look, Output, VideoWriter};
use crate::picture::{fill_black, fit, new_frame, Rect, Scaler, VideoSource};
use crate::sound::{AacWriter, Stretch, TrackReader, RATE};
use anl_core::i18n::{tr, Text};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::ptr;

/// The length of a piece that goes on until its video ends.
pub(crate) const OPEN_END: f64 = 1.0e6;
/// Sound fades this many samples at every cut, so none of them clicks.
const RAMP: i64 = 240;

fn one() -> f64 {
    1.0
}

/// One piece of the edit: a stretch of a video.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Clip {
    pub path: PathBuf,
    /// Seconds in the video.
    pub start: f64,
    pub end: f64,
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default = "one")]
    pub volume: f64,
}

impl Clip {
    fn secs(&self) -> f64 {
        (self.end - self.start) / self.speed
    }
}

/// The visible part of the pictures, as fractions of their size.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Writing on the video, drawn by the window and sent as a picture.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TextPicture {
    /// Place and size as fractions of the finished picture.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Seconds in the edit.
    pub start: f64,
    pub end: f64,
    pub pixels_w: usize,
    pub pixels_h: usize,
    /// Red, green, blue and opacity of every pixel, as base64.
    pub rgba: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Best,
    #[default]
    Good,
    Light,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EditPlan {
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub crop: Option<Crop>,
    /// Size of the finished picture.
    pub width: u32,
    pub height: u32,
    /// Loudness of the separate tracks (computer, microphone). Empty: the recorded mix.
    #[serde(default)]
    pub track_volumes: Vec<f64>,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default)]
    pub texts: Vec<TextPicture>,
    #[serde(default)]
    pub quality: Quality,
}

impl EditPlan {
    /// A video as it is, from start to end.
    pub(crate) fn whole(path: &Path, width: u32, height: u32) -> Self {
        Self {
            clips: vec![Clip { path: path.into(), start: 0.0, end: OPEN_END, speed: 1.0, volume: 1.0 }],
            crop: None,
            width,
            height,
            track_volumes: Vec::new(),
            fade_in: 0.0,
            fade_out: 0.0,
            texts: Vec::new(),
            quality: Quality::Good,
        }
    }

    /// Brings all values into their limits and joins pieces that follow each other anyway.
    pub fn checked(mut self) -> Result<Self> {
        let mut clips: Vec<Clip> = Vec::with_capacity(self.clips.len());
        for mut c in self.clips {
            c.start = finite(c.start).max(0.0);
            c.end = finite(c.end);
            c.speed = if c.speed.is_finite() { c.speed.clamp(0.25, 4.0) } else { 1.0 };
            c.volume = finite(c.volume).clamp(0.0, 3.0);
            if c.end - c.start < 0.02 {
                continue;
            }
            match clips.last_mut() {
                Some(b) if b.path == c.path && (b.end - c.start).abs() < 0.001 && b.speed == c.speed && b.volume == c.volume => {
                    b.end = c.end;
                }
                _ => clips.push(c),
            }
        }
        if clips.is_empty() || clips.len() > 1000 {
            return Err(Error::msg(tr(Text::EditEmpty)));
        }
        self.clips = clips;
        self.width = self.width.clamp(64, 4096) & !1;
        self.height = self.height.clamp(64, 4096) & !1;
        self.fade_in = finite(self.fade_in).clamp(0.0, 30.0);
        self.fade_out = finite(self.fade_out).clamp(0.0, 30.0);
        self.track_volumes.truncate(8);
        for v in &mut self.track_volumes {
            *v = finite(*v).clamp(0.0, 3.0);
        }
        self.crop = self.crop.map(|c| {
            let (w, h) = (finite(c.w).clamp(0.02, 1.0), finite(c.h).clamp(0.02, 1.0));
            Crop { x: finite(c.x).clamp(0.0, 1.0 - w), y: finite(c.y).clamp(0.0, 1.0 - h), w, h }
        });
        Ok(self)
    }

    pub fn duration(&self) -> f64 {
        self.clips.iter().map(Clip::secs).sum()
    }

    pub(crate) fn uses(&self, path: &Path) -> bool {
        self.clips.iter().any(|c| crate::jobs::same_file(&c.path, path))
    }

    /// Every video of the edit once.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for c in &self.clips {
            if !files.contains(&c.path) {
                files.push(c.path.clone());
            }
        }
        files
    }

    /// Where each piece begins in the finished video.
    fn starts(&self) -> Vec<f64> {
        let mut at = 0.0;
        self.clips
            .iter()
            .map(|c| {
                let begins = at;
                at += c.secs();
                begins
            })
            .collect()
    }

    /// How visible (and loud) the edit is at `t`, for the fades.
    fn fade(&self, t: f64, total: f64) -> f64 {
        let part = |at: f64, len: f64| if len > 0.0 { (at / len).clamp(0.0, 1.0) } else { 1.0 };
        part(t, self.fade_in) * part(total - t, self.fade_out)
    }

    /// The moments marked in the recordings, where they are in the finished video.
    fn marks(&self) -> Vec<f64> {
        let known: Vec<(PathBuf, Vec<f64>)> = self.files().into_iter().map(|p| (p.clone(), read_marks(&p))).collect();
        let mut marks = Vec::new();
        for (c, begins) in self.clips.iter().zip(self.starts()) {
            let of_file = known.iter().find(|k| k.0 == c.path).map_or(&[][..], |k| &k.1);
            marks.extend(of_file.iter().filter(|m| **m > c.start && **m < c.end).map(|m| begins + (m - c.start) / c.speed));
        }
        marks.sort_by(f64::total_cmp);
        marks.retain(|m| *m >= 0.05);
        marks
    }
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// Which piece is on at `t`.
fn clip_at(starts: &[f64], t: f64) -> usize {
    starts.partition_point(|s| *s <= t + 1e-9).saturating_sub(1)
}

// ─────────────────────────── Text ───────────────────────────

/// A text ready to be laid over pictures of one size.
struct Overlay {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    start: f64,
    end: f64,
    /// Brightness and opacity per pixel; two colours and opacity per 2x2 pixels.
    luma: Vec<[u8; 2]>,
    chroma: Vec<[u8; 3]>,
}

impl Overlay {
    fn new(t: &TextPicture, out_w: usize, out_h: usize) -> Option<Self> {
        let rgba = from_base64(&t.rgba)?;
        let (sw, sh) = (t.pixels_w, t.pixels_h);
        if sw == 0 || sh == 0 || rgba.len() < sw.checked_mul(sh)?.checked_mul(4)? {
            return None;
        }
        let even = |v: f64, max: usize| (finite(v).clamp(0.0, max as f64) / 2.0).round() as usize * 2;
        // The part outside the picture is cut off.
        let (left, top) = (finite(t.x) * out_w as f64, finite(t.y) * out_h as f64);
        let (full_w, full_h) = (finite(t.w) * out_w as f64, finite(t.h) * out_h as f64);
        if full_w < 2.0 || full_h < 2.0 {
            return None;
        }
        let (x, y) = (even(left, out_w), even(top, out_h));
        let (x2, y2) = (even(left + full_w, out_w), even(top + full_h, out_h));
        if x2 <= x || y2 <= y {
            return None;
        }
        let (w, h) = (x2 - x, y2 - y);
        let (kx, ky) = (sw as f64 / full_w, sh as f64 / full_h);
        // Colours are averaged by opacity, so letters get no dark edge.
        let mut px = vec![[0.0f32; 4]; w * h];
        for row in 0..h {
            let from = (((y + row) as f64 - top) * ky).max(0.0);
            let y1 = (from as usize).min(sh - 1);
            let y2 = ((from + ky).ceil() as usize).clamp(y1 + 1, sh);
            for col in 0..w {
                let from = (((x + col) as f64 - left) * kx).max(0.0);
                let x1 = (from as usize).min(sw - 1);
                let x2 = ((from + kx).ceil() as usize).clamp(x1 + 1, sw);
                let mut sum = [0.0f32; 4];
                for sy in y1..y2 {
                    for p in rgba[(sy * sw + x1) * 4..(sy * sw + x2) * 4].chunks(4) {
                        let a = p[3] as f32;
                        for i in 0..3 {
                            sum[i] += p[i] as f32 * a;
                        }
                        sum[3] += a;
                    }
                }
                let n = ((x2 - x1) * (y2 - y1)) as f32;
                px[row * w + col] = [sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n];
            }
        }
        let colour = |p: [f32; 4]| {
            let a = p[3].max(0.001);
            let (r, g, b) = (p[0] / a, p[1] / a, p[2] / a);
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let to = |v: f32| v.round().clamp(0.0, 255.0) as u8;
            (
                to(16.0 + y * 219.0 / 255.0),
                to(128.0 + (b - y) / 1.8556 * 224.0 / 255.0),
                to(128.0 + (r - y) / 1.5748 * 224.0 / 255.0),
                to(p[3]),
            )
        };
        let luma = px.iter().map(|p| colour(*p)).map(|c| [c.0, c.3]).collect();
        let mut chroma = Vec::with_capacity(w * h / 4);
        for row in (0..h).step_by(2) {
            for col in (0..w).step_by(2) {
                let mut sum = [0.0f32; 4];
                for i in [row * w + col, row * w + col + 1, (row + 1) * w + col, (row + 1) * w + col + 1] {
                    for (s, v) in sum.iter_mut().zip(px[i]) {
                        *s += v / 4.0;
                    }
                }
                let c = colour(sum);
                chroma.push([c.1, c.2, c.3]);
            }
        }
        Some(Self { x, y, w, h, start: t.start, end: t.end, luma, chroma })
    }

    unsafe fn draw(&self, f: *mut ff::AVFrame) {
        let mix = |under: *mut u8, over: u8, a: u8| {
            let (u, o, a) = (*under as i32, over as i32, a as i32);
            *under = (u + ((o - u) * a + if o >= u { 127 } else { -127 }) / 255) as u8;
        };
        for row in 0..self.h {
            let line = (*f).data[0].add((self.y + row) * (*f).linesize[0] as usize + self.x);
            for (col, p) in self.luma[row * self.w..(row + 1) * self.w].iter().enumerate() {
                if p[1] != 0 {
                    mix(line.add(col), p[0], p[1]);
                }
            }
        }
        let half = self.w / 2;
        for row in 0..self.h / 2 {
            let at = |i: usize| (*f).data[i].add((self.y / 2 + row) * (*f).linesize[i] as usize + self.x / 2);
            let (u, v) = (at(1), at(2));
            for (col, p) in self.chroma[row * half..(row + 1) * half].iter().enumerate() {
                if p[2] != 0 {
                    mix(u.add(col), p[0], p[2]);
                    mix(v.add(col), p[1], p[2]);
                }
            }
        }
    }
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut n) = (0u32, 0);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

unsafe fn darken(f: *mut ff::AVFrame, k: f64) {
    let k = (k * 256.0).round() as i32;
    for i in 0..3 {
        let (div, zero) = if i == 0 { (1, 16) } else { (2, 128) };
        let table: Vec<u8> = (0..256).map(|v| (zero + ((v - zero) * k >> 8)).clamp(0, 255) as u8).collect();
        let (w, h) = ((*f).width as usize / div, (*f).height as usize / div);
        for y in 0..h {
            let line = std::slice::from_raw_parts_mut((*f).data[i].add(y * (*f).linesize[i] as usize), w);
            for v in line {
                *v = table[*v as usize];
            }
        }
    }
}

// ─────────────────────────── Pictures ───────────────────────────

/// Open videos, the one used last at the end.
pub(crate) type Sources = Vec<(PathBuf, VideoSource)>;

fn source<'a>(open: &'a mut Sources, path: &Path) -> Result<&'a mut VideoSource> {
    match open.iter().position(|s| s.0 == path) {
        Some(i) => {
            let s = open.remove(i);
            open.push(s);
        }
        None => {
            let s = VideoSource::open(path, false)?;
            if open.len() >= 4 {
                open.remove(0);
            }
            open.push((path.into(), s));
        }
    }
    Ok(&mut open.last_mut().unwrap().1)
}

/// Draws the edit at any moment.
pub(crate) struct Renderer {
    plan: EditPlan,
    starts: Vec<f64>,
    total: f64,
    w: usize,
    h: usize,
    sources: Sources,
    scaler: Option<((i32, i32), Scaler)>,
    /// The bare picture, and which one it is.
    base: FrameGuard,
    shown: Option<(usize, f64)>,
    /// With text and fades.
    done: FrameGuard,
    texts: Vec<Overlay>,
    /// The last video has no more pictures.
    pub(crate) over: bool,
}

// Used by one thread at a time.
unsafe impl Send for Renderer {}

impl Renderer {
    /// `w` and `h`: size of the pictures, smaller than the finished video for previews.
    /// `sources`: videos that are open already.
    pub(crate) fn new(plan: &EditPlan, w: usize, h: usize, sources: Sources) -> Result<Self> {
        let (w, h) = ((w & !1).max(2), (h & !1).max(2));
        let format = ff::AV_PIX_FMT_YUV420P as i32;
        unsafe {
            Ok(Self {
                starts: plan.starts(),
                total: plan.duration(),
                texts: plan.texts.iter().filter_map(|t| Overlay::new(t, w, h)).collect(),
                plan: plan.clone(),
                w,
                h,
                sources,
                scaler: None,
                base: new_frame(w, h, format)?,
                shown: None,
                done: new_frame(w, h, format)?,
                over: false,
            })
        }
    }

    pub(crate) fn into_sources(self) -> Sources {
        self.sources
    }

    /// Pictures per second: as many as the best of the videos has.
    fn fps(&mut self) -> Result<i32> {
        let mut fps = 0;
        for p in self.plan.files() {
            fps = fps.max(source(&mut self.sources, &p)?.fps);
        }
        Ok(fps.max(15))
    }

    pub(crate) fn picture(&mut self, t: f64) -> Result<*const ff::AVFrame> {
        let i = clip_at(&self.starts, t);
        let clip = &self.plan.clips[i];
        let last = (clip.end - 0.01).max(clip.start);
        // A little later than exact: times in the files are rounded.
        let at = (clip.start + (t - self.starts[i]) * clip.speed).clamp(clip.start, last) + 0.004;
        let video = source(&mut self.sources, &clip.path)?;
        unsafe {
            let Some(frame) = video.frame_at(at) else {
                self.over = clip.end >= OPEN_END;
                fill_black(self.base.0);
                self.shown = None;
                return Ok(self.base.0);
            };
            self.over = clip.end >= OPEN_END && video.over(at);
            let key = (i, video.shown());
            if self.shown != Some(key) {
                let size = ((*frame).width, (*frame).height);
                // Pieces of other videos can have another size; so can one recording of a window.
                if self.scaler.as_ref().is_none_or(|s| s.0 != size) {
                    let from = visible(size, self.plan.crop);
                    self.scaler = Some((size, Scaler::new(from, fit(from.w, from.h, self.w, self.h))));
                    fill_black(self.base.0);
                }
                self.scaler.as_ref().unwrap().1.draw(frame, self.base.0)?;
                self.shown = Some(key);
            }
            let fade = self.plan.fade(t, self.total);
            let texts = self.texts.iter().filter(|x| t >= x.start - 0.001 && t < x.end).collect::<Vec<_>>();
            if texts.is_empty() && fade >= 1.0 {
                return Ok(self.base.0);
            }
            let r = ff::av_frame_copy(self.done.0, self.base.0);
            if r < 0 {
                return Err(ffe("copy picture", r));
            }
            for x in texts {
                x.draw(self.done.0);
            }
            if fade < 1.0 {
                darken(self.done.0, fade);
            }
            Ok(self.done.0)
        }
    }
}

/// The part of a picture that the crop leaves, in even pixels.
fn visible(size: (i32, i32), crop: Option<Crop>) -> Rect {
    let (w, h) = ((size.0.max(2) & !1) as usize, (size.1.max(2) & !1) as usize);
    let Some(c) = crop else { return Rect { x: 0, y: 0, w, h } };
    let even = |v: f64, max: usize| ((v * max as f64 / 2.0).round() as usize * 2).min(max);
    let (rw, rh) = (even(c.w, w).max(2), even(c.h, h).max(2));
    Rect { x: even(c.x, w).min(w - rw), y: even(c.y, h).min(h - rh), w: rw, h: rh }
}

// ─────────────────────────── Sound ───────────────────────────

/// Mixes the sound of the edit from any moment on, piece after piece.
struct Mixer {
    plan: EditPlan,
    /// First sample of each piece, and the end of the last one.
    edges: Vec<i64>,
    at: i64,
    /// Open tracks with the loudness they get.
    tracks: Vec<(TrackReader, f32)>,
    open: Option<usize>,
    stretch: Option<Stretch>,
}

impl Mixer {
    fn new(plan: &EditPlan, from: f64) -> Self {
        let mut edges: Vec<i64> = plan.starts().iter().map(|s| (s * RATE as f64).round() as i64).collect();
        edges.push((plan.duration() * RATE as f64).round() as i64);
        Self { plan: plan.clone(), edges, at: (from * RATE as f64).round() as i64, tracks: Vec::new(), open: None, stretch: None }
    }

    /// Opens what piece `i` needs. A video without sound is silent.
    fn enter(&mut self, i: usize) {
        let clip = &self.plan.clips[i];
        let same = self.open.is_some_and(|o| self.plan.clips[o].path == clip.path);
        if !same {
            self.tracks.clear();
            // Track 1 is everything mixed, the following ones are its parts.
            for (n, v) in self.plan.track_volumes.iter().enumerate() {
                if let Ok(t) = TrackReader::open(&clip.path, n + 1) {
                    self.tracks.push((t, *v as f32));
                }
            }
            if self.tracks.is_empty() {
                self.tracks.extend(TrackReader::open(&clip.path, 0).ok().map(|t| (t, 1.0)));
            }
        }
        self.open = Some(i);
        self.stretch = (clip.speed != 1.0).then(|| {
            let done = (self.at - self.edges[i]) as f64 * clip.speed;
            Stretch::new((clip.start * RATE as f64 + done).round() as i64, clip.speed)
        });
    }

    fn piece(&self) -> usize {
        self.edges[..self.edges.len() - 1].partition_point(|e| *e <= self.at).saturating_sub(1)
    }

    fn next(&mut self, n: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        let mut done = 0;
        while done < n {
            let i = self.piece();
            let (first, end) = (self.edges[i], self.edges[i + 1]);
            if self.at >= end {
                break;
            }
            if self.open != Some(i) {
                self.enter(i);
            }
            let part = ((end - self.at) as usize).min(n - done);
            let (pl, pr) = (&mut l[done..done + part], &mut r[done..done + part]);
            let clip = &self.plan.clips[i];
            let tracks = &mut self.tracks;
            match &mut self.stretch {
                None => {
                    let from = (clip.start * RATE as f64).round() as i64 + self.at - first;
                    for (t, v) in tracks {
                        t.mix_into(from, *v, pl, pr);
                    }
                }
                Some(s) => {
                    while s.ready.0.len() < part {
                        s.next(&mut |from, l, r| {
                            for (t, v) in tracks.iter_mut() {
                                t.mix_into(from, *v, l, r);
                            }
                        });
                    }
                    for (to, v) in pl.iter_mut().zip(s.ready.0.drain(..part)) {
                        *to = v;
                    }
                    for (to, v) in pr.iter_mut().zip(s.ready.1.drain(..part)) {
                        *to = v;
                    }
                }
            }
            let total = self.edges[self.edges.len() - 1] as f64 / RATE as f64;
            let fades = self.plan.fade_in > 0.0 || self.plan.fade_out > 0.0;
            for (k, (l, r)) in pl.iter_mut().zip(pr.iter_mut()).enumerate() {
                let at = self.at + k as i64;
                let edge = (at - first + 1).min(end - at).min(RAMP) as f32 / RAMP as f32;
                let mut v = clip.volume as f32 * edge;
                if fades {
                    v *= self.plan.fade(at as f64 / RATE as f64, total) as f32;
                }
                *l *= v;
                *r *= v;
            }
            self.at += part as i64;
            done += part;
        }
        (l, r)
    }
}

// ─────────────────────────── Making the video ───────────────────────────

fn encode(plan: &EditPlan, size: (usize, usize), from: f64, look: Look, mut out: Output, job: &Job) -> Result<()> {
    let live = look == Look::Live;
    let mut pictures = Renderer::new(plan, size.0, size.1, Vec::new())?;
    let fps = if live { pictures.fps()?.min(60) } else { pictures.fps()? } as i64;
    let mut sound = Mixer::new(plan, from);
    let left = plan.duration() - from;
    let frames = ((left * fps as f64).round() as i64).max(1);
    unsafe {
        let (w, h) = (pictures.w as i32, pictures.h as i32);
        // Opening the encoder takes as long as finding the first picture and sound: both at once.
        let mut video = std::thread::scope(|s| {
            s.spawn(|| pictures.picture(from).is_ok());
            s.spawn(|| sound.enter(sound.piece()));
            VideoWriter::new(&out, look, w, h, fps as i32)
        })?;
        let st = ff::avformat_new_stream(out.ctx, ptr::null());
        let mut audio = AacWriter::new(st, RATE as i32)?;
        if !live {
            anl_mux::write_marks(out.ctx as _, &plan.marks(), plan.duration());
        }
        out.begin()?;
        let mut mixed = 0;
        for n in 0..frames {
            job.go_on()?;
            let picture = pictures.picture(from + n as f64 / fps as f64)?;
            if pictures.over {
                break;
            }
            video.push(&out, picture, n * 90_000 / fps)?;
            let until = (n + 1) * RATE / fps;
            let (l, r) = sound.next((until - mixed) as usize);
            mixed = until;
            audio.push(&l, &r);
            audio.write(out.ctx, out.pkt.0, false)?;
            job.set_progress(n as f64 / frames as f64);
        }
        video.finish(&out)?;
        audio.write(out.ctx, out.pkt.0, true)?;
        out.finish()
    }
}

/// Writes the finished edit.
pub(crate) fn export(plan: &EditPlan, dst: &Path, job: &Job) -> Result<()> {
    let look = match plan.quality {
        Quality::Best => Look::Best,
        Quality::Good => Look::Good,
        Quality::Light => Look::Light,
    };
    encode(plan, (plan.width as usize, plan.height as usize), 0.0, look, Output::file(dst)?, job)
}

/// Sends the edit from `from` on, as it is being made, until it ends or nobody listens any more.
pub(crate) fn stream(plan: &EditPlan, from: f64, most: (usize, usize), to: &mut dyn std::io::Write) -> Result<()> {
    let size = preview_size(plan, most.0, most.1);
    let from = finite(from).clamp(0.0, (plan.duration() - 0.05).max(0.0));
    encode(plan, size, from, Look::Live, Output::live(to)?, &Job::hidden())
}

/// The size of the finished picture, made smaller to fit into `w` x `h`.
pub(crate) fn preview_size(plan: &EditPlan, w: usize, h: usize) -> (usize, usize) {
    let (pw, ph) = (plan.width as f64, plan.height as f64);
    let k = (w as f64 / pw).min(h as f64 / ph).min(1.0);
    let even = |v: f64| ((v * k / 2.0).round() as usize * 2).max(64);
    (even(pw), even(ph))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: f64, end: f64) -> Clip {
        Clip { path: "a.mp4".into(), start, end, speed: 1.0, volume: 1.0 }
    }

    fn plan(clips: Vec<Clip>) -> EditPlan {
        EditPlan { clips, ..EditPlan::whole(Path::new("a.mp4"), 1920, 1080) }
    }

    #[test]
    fn pieces_that_follow_each_other_become_one() {
        let p = plan(vec![clip(0.0, 2.0), clip(2.0, 5.0), clip(7.0, 8.0), Clip { speed: 2.0, ..clip(8.0, 10.0) }]);
        let p = p.checked().unwrap();
        assert_eq!(p.clips.len(), 3);
        assert_eq!(p.clips[0], clip(0.0, 5.0));
        assert!((p.duration() - 7.0).abs() < 1e-9);
        assert_eq!(p.starts(), vec![0.0, 5.0, 6.0]);
    }

    #[test]
    fn senseless_values_are_brought_into_their_limits() {
        let mut p = plan(vec![Clip { speed: 99.0, volume: f64::NAN, ..clip(-3.0, 8.0) }, clip(4.0, 4.0)]);
        (p.width, p.height, p.fade_in) = (1919, 9999, f64::INFINITY);
        p.crop = Some(Crop { x: 0.9, y: -1.0, w: 0.5, h: 2.0 });
        let p = p.checked().unwrap();
        assert_eq!(p.clips, vec![Clip { speed: 4.0, volume: 0.0, ..clip(0.0, 8.0) }]);
        assert_eq!((p.width, p.height, p.fade_in), (1918, 4096, 0.0));
        assert_eq!(p.crop, Some(Crop { x: 0.5, y: 0.0, w: 0.5, h: 1.0 }));
        assert!(plan(vec![clip(3.0, 3.0)]).checked().is_err());
    }

    #[test]
    fn every_moment_belongs_to_one_piece() {
        let starts = [0.0, 2.0, 5.5];
        assert_eq!([0.0, 1.999, 2.0, 5.0, 5.5, 99.0].map(|t| clip_at(&starts, t)), [0, 0, 1, 1, 2, 2]);
    }

    #[test]
    fn fades_begin_and_end_dark() {
        let p = EditPlan { fade_in: 1.0, fade_out: 2.0, ..plan(vec![clip(0.0, 10.0)]) };
        assert_eq!([0.0, 0.5, 1.0, 8.0, 9.0, 10.0].map(|t| p.fade(t, 10.0)), [0.0, 0.5, 1.0, 1.0, 0.5, 0.0]);
    }

    #[test]
    fn the_crop_is_a_part_in_even_pixels() {
        let all = visible((1920, 1080), None);
        assert_eq!(all, Rect { x: 0, y: 0, w: 1920, h: 1080 });
        let upright = visible((1920, 1080), Some(Crop { x: 0.341796875, y: 0.0, w: 0.31640625, h: 1.0 }));
        assert_eq!(upright, Rect { x: 656, y: 0, w: 608, h: 1080 });
    }

    #[test]
    fn base64_is_read() {
        assert_eq!(from_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(from_base64("not base64!"), None);
    }

    #[test]
    fn text_covers_exactly_its_place() {
        // A white, fully opaque 2x2 picture stretched over the right half.
        let t = TextPicture {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 1.0,
            start: 0.0,
            end: 1.0,
            pixels_w: 2,
            pixels_h: 2,
            rgba: "/".repeat(21) + "w==",
        };
        assert_eq!(from_base64(&t.rgba).unwrap(), vec![255; 16]);
        unsafe {
            let f = new_frame(64, 64, ff::AV_PIX_FMT_YUV420P as i32).unwrap();
            fill_black(f.0);
            Overlay::new(&t, 64, 64).unwrap().draw(f.0);
            let at = |x: usize, y: usize| *(*f.0).data[0].add(y * (*f.0).linesize[0] as usize + x);
            assert_eq!([at(31, 10), at(32, 10), at(63, 63), at(0, 0)], [16, 235, 235, 16]);
            assert_eq!(*(*f.0).data[1].add(20), 128);
        }
    }
}
