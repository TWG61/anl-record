//! The quick cut: parts of one video copied as they are. Takes seconds and loses nothing, but a
//! part can only begin at a complete picture, up to about two seconds before the wanted place.

use crate::jobs::Job;
use crate::media::{cpath, ffe, read_marks, InFmt, Output, PktGuard};
use crate::render::Clip;
use anl_core::i18n::{tr, Text};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use std::path::Path;
use std::ptr;

struct Input {
    fmt: InFmt,
    video: i32,
    pkt: PktGuard,
}

impl Input {
    unsafe fn open(path: &Path) -> Result<Self> {
        let cp = cpath(path)?;
        let mut raw: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut raw, cp.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 || raw.is_null() {
            return Err(ffe("open video", r));
        }
        let fmt = InFmt(raw);
        let _ = ff::avformat_find_stream_info(fmt.0, ptr::null_mut());
        let video = (0..(*fmt.0).nb_streams as i32)
            .find(|i| (*(*(*(*fmt.0).streams.add(*i as usize))).codecpar).codec_type == ff::AVMEDIA_TYPE_VIDEO as _)
            .ok_or_else(|| Error::msg(tr(Text::NoVideoInFile)))?;
        Ok(Self { fmt, video, pkt: PktGuard(ff::av_packet_alloc()) })
    }

    unsafe fn tb(&self, stream: i32) -> f64 {
        let tb = (*(*(*self.fmt.0).streams.add(stream as usize))).time_base;
        tb.num as f64 / tb.den.max(1) as f64
    }

    /// Jumps to the complete picture at or before `t` and returns its time.
    unsafe fn seek(&mut self, t: f64) -> Result<f64> {
        let ts = ((t + 0.002) / self.tb(self.video)) as i64;
        let r = ff::av_seek_frame(self.fmt.0, self.video, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
        if r < 0 {
            return Err(ffe("seek", r));
        }
        loop {
            let r = ff::av_read_frame(self.fmt.0, self.pkt.0);
            if r < 0 {
                return Err(ffe("read after seek", r));
            }
            let p = self.pkt.0;
            let found = (*p).stream_index == self.video && (*p).flags & ff::AV_PKT_FLAG_KEY as i32 != 0;
            let at = if (*p).pts != ff::NOPTS { (*p).pts } else { (*p).dts } as f64 * self.tb(self.video);
            ff::av_packet_unref(p);
            if found {
                // Once more, so that nothing after this place has been read yet.
                ff::av_seek_frame(self.fmt.0, self.video, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
                return Ok(at);
            }
        }
    }
}

/// All `clips` must be of the same video, at normal speed and loudness.
pub(crate) fn cut(clips: &[Clip], dst: &Path, job: &Job) -> Result<()> {
    let Some(first) = clips.first() else { return Err(Error::msg(tr(Text::EditEmpty))) };
    unsafe {
        let mut input = Input::open(&first.path)?;
        let mut parts = Vec::with_capacity(clips.len());
        for c in clips {
            parts.push((input.seek(c.start)?, c.end));
        }
        let total: f64 = parts.iter().map(|(a, b)| b - a).sum();

        let mut out = Output::file(dst)?;
        let mut to: Vec<i32> = Vec::new();
        for i in 0..(*input.fmt.0).nb_streams as i32 {
            let ist = *(*input.fmt.0).streams.add(i as usize);
            let par = (*ist).codecpar;
            if i != input.video && (*par).codec_type != ff::AVMEDIA_TYPE_AUDIO as _ {
                to.push(-1);
                continue;
            }
            let ost = ff::avformat_new_stream(out.ctx, ptr::null());
            ff::avcodec_parameters_copy((*ost).codecpar, par);
            let hevc = (*par).codec_id == ff::AV_CODEC_ID_HEVC as _;
            (*(*ost).codecpar).codec_tag = if hevc { u32::from_le_bytes(*b"hvc1") } else { 0 };
            (*ost).time_base = (*ist).time_base;
            (*ost).avg_frame_rate = (*ist).avg_frame_rate;
            if !(*ist).metadata.is_null() {
                ff::av_dict_copy(&mut (*ost).metadata, (*ist).metadata, 0);
            }
            to.push((*ost).index);
        }
        let marks = read_marks(&first.path);
        let mut kept = Vec::new();
        let mut at = 0.0;
        for (a, b) in &parts {
            kept.extend(marks.iter().filter(|m| **m > *a && **m < *b).map(|m| at + m - a).filter(|m| *m >= 0.05));
            at += b - a;
        }
        anl_mux::write_marks(out.ctx as _, &kept, total);
        out.begin()?;

        let mut last_dts = vec![i64::MIN; to.len()];
        let mut done = 0.0;
        for (n, (from, end)) in parts.iter().enumerate() {
            input.seek(clips[n].start)?;
            let mut video_over = false;
            while ff::av_read_frame(input.fmt.0, input.pkt.0) >= 0 {
                job.go_on()?;
                let p = input.pkt.0;
                let si = (*p).stream_index;
                let tb = input.tb(si);
                let time = |ts: i64| ts as f64 * tb;
                let dts = if (*p).dts != ff::NOPTS { (*p).dts } else { (*p).pts };
                let pts = if (*p).pts != ff::NOPTS { (*p).pts } else { dts };
                let is_video = si == input.video;
                if is_video && time(dts) + 0.002 >= *end {
                    video_over = true;
                }
                // The tracks are stored a little apart: read on until the sound is complete too.
                if video_over && time(dts) > end + 1.0 {
                    ff::av_packet_unref(p);
                    break;
                }
                let wanted = if is_video { !video_over } else { time(pts) + 0.001 >= *from && time(pts) + 0.001 < *end };
                if to[si as usize] < 0 || !wanted {
                    ff::av_packet_unref(p);
                    continue;
                }
                let shift = ((done - from) / tb).round() as i64;
                (*p).dts = dts + shift;
                (*p).pts = pts + shift;
                let ist = *(*input.fmt.0).streams.add(si as usize);
                let ost = *(*out.ctx).streams.add(to[si as usize] as usize);
                ff::av_packet_rescale_ts(p, (*ist).time_base, (*ost).time_base);
                let last = &mut last_dts[si as usize];
                (*p).dts = (*p).dts.max(last.saturating_add(1));
                (*p).pts = (*p).pts.max((*p).dts);
                *last = (*p).dts;
                (*p).stream_index = to[si as usize];
                (*p).pos = -1;
                if is_video {
                    job.set_progress((done + time(dts) - from) / total);
                }
                let r = ff::av_interleaved_write_frame(out.ctx, p);
                if r < 0 {
                    return Err(ffe("write packet", r));
                }
            }
            done += end - from;
        }
        out.finish()
    }
}
