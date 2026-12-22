//! Multi-track crash-safe MKV writing, lossless MKV → MP4 remuxing, and
//! direct RAM-to-MP4 clip muxing for Instant Replay.

use anl_core::i18n::{fill, tr, Text};
use anl_core::{AudioStreamParams, Codec, EncodedPacket, Error, Result, StreamKind, StreamParams};
use anl_ffmpeg_sys as ff;
use std::collections::HashMap;
use std::ffi::CString;
use std::path::Path;
use std::ptr;

fn ffe(ctx: &str, code: i32) -> Error {
    Error::Ffmpeg(format!("{ctx}: {} ({code})", ff::err_string(code)))
}

fn cpath(p: &Path) -> Result<CString> {
    let s = p.to_str().ok_or_else(|| Error::msg("path is not valid UTF-8"))?;
    CString::new(s).map_err(|_| Error::msg("path contains NUL"))
}

fn codec_id(c: Codec) -> ff::AVCodecID {
    match c {
        Codec::Av1 => ff::AV_CODEC_ID_AV1,
        Codec::Hevc => ff::AV_CODEC_ID_HEVC,
        Codec::H264 => ff::AV_CODEC_ID_H264,
    }
}

unsafe fn set_extradata(par: *mut ff::AVCodecParameters, data: &[u8]) {
    if !data.is_empty() {
        let pad = ff::AV_INPUT_BUFFER_PADDING_SIZE as usize;
        let buf = ff::av_mallocz(data.len() + pad) as *mut u8;
        ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
        (*par).extradata = buf;
        (*par).extradata_size = data.len() as i32;
    }
}

unsafe fn add_video_stream(fmt: *mut ff::AVFormatContext, p: &StreamParams, is_mp4: bool) -> Result<*mut ff::AVStream> {
    let stream = ff::avformat_new_stream(fmt, ptr::null());
    if stream.is_null() {
        return Err(Error::msg("avformat_new_stream(video) failed"));
    }
    let par = (*stream).codecpar;
    (*par).codec_type = ff::AVMEDIA_TYPE_VIDEO as _;
    (*par).codec_id = codec_id(p.codec) as _;
    if is_mp4 && p.codec == Codec::Hevc {
        (*par).codec_tag = u32::from_le_bytes(*b"hvc1");
    }
    (*par).width = p.width as i32;
    (*par).height = p.height as i32;
    (*par).color_range = ff::AVCOL_RANGE_MPEG as _;
    (*par).color_space = ff::AVCOL_SPC_BT709 as _;
    (*par).color_primaries = ff::AVCOL_PRI_BT709 as _;
    (*par).color_trc = ff::AVCOL_TRC_BT709 as _;
    set_extradata(par, &p.extradata);
    (*stream).time_base = ff::rational(p.time_base.0, p.time_base.1);
    (*stream).avg_frame_rate = ff::rational(p.fps as i32, 1);
    Ok(stream)
}

unsafe fn add_audio_stream(fmt: *mut ff::AVFormatContext, a: &AudioStreamParams) -> Result<*mut ff::AVStream> {
    let stream = ff::avformat_new_stream(fmt, ptr::null());
    if stream.is_null() {
        return Err(Error::msg("avformat_new_stream(audio) failed"));
    }
    let par = (*stream).codecpar;
    (*par).codec_type = ff::AVMEDIA_TYPE_AUDIO as _;
    (*par).codec_id = ff::AV_CODEC_ID_OPUS as _;
    (*par).sample_rate = a.sample_rate as i32;
    (*par).bit_rate = a.bitrate_kbps as i64 * 1000;
    (*par).frame_size = 960;
    ff::av_channel_layout_default(&mut (*par).ch_layout, a.channels as i32);
    set_extradata(par, &a.extradata);
    (*stream).time_base = ff::rational(a.time_base.0, a.time_base.1);
    if !a.title.is_empty() {
        if let (Ok(k), Ok(v)) = (CString::new("title"), CString::new(a.title.as_str())) {
            ff::av_dict_set(&mut (*stream).metadata, k.as_ptr(), v.as_ptr(), 0);
        }
    }
    Ok(stream)
}

struct StreamSlot {
    index: i32,
    stream: *mut ff::AVStream,
    src_tb: ff::AVRational,
    last_dts: Option<i64>,
}

/// Streams compressed video + multi-track Opus audio packets into a crash-safe MKV.
pub struct MkvWriter {
    fmt: *mut ff::AVFormatContext,
    slots: HashMap<StreamKind, StreamSlot>,
    pkt: *mut ff::AVPacket,
    finished: bool,
    pub bytes: u64,
}

unsafe impl Send for MkvWriter {}

impl MkvWriter {
    pub fn create(path: &Path, video: &StreamParams, audio: &[AudioStreamParams]) -> Result<Self> {
        unsafe {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let cpath = cpath(path)?;
            let mut fmt: *mut ff::AVFormatContext = ptr::null_mut();
            let fname = CString::new("matroska").unwrap();
            let r = ff::avformat_alloc_output_context2(&mut fmt, ptr::null(), fname.as_ptr(), cpath.as_ptr());
            if r < 0 || fmt.is_null() {
                return Err(ffe("avformat_alloc_output_context2(matroska)", r));
            }

            let mut slots = HashMap::new();
            let vstream = match add_video_stream(fmt, video, false) {
                Ok(s) => s,
                Err(e) => {
                    ff::avformat_free_context(fmt);
                    return Err(e);
                }
            };
            slots.insert(
                StreamKind::Video,
                StreamSlot {
                    index: 0,
                    stream: vstream,
                    src_tb: ff::rational(video.time_base.0, video.time_base.1),
                    last_dts: None,
                },
            );

            for (i, a) in audio.iter().enumerate() {
                match add_audio_stream(fmt, a) {
                    Ok(s) => {
                        slots.insert(
                            a.kind,
                            StreamSlot {
                                index: (i + 1) as i32,
                                stream: s,
                                src_tb: ff::rational(a.time_base.0, a.time_base.1),
                                last_dts: None,
                            },
                        );
                    }
                    Err(e) => {
                        ff::avformat_free_context(fmt);
                        return Err(e);
                    }
                }
            }

            let r = ff::avio_open(&mut (*fmt).pb, cpath.as_ptr(), ff::AVIO_FLAG_WRITE as i32);
            if r < 0 {
                ff::avformat_free_context(fmt);
                return Err(ffe("avio_open", r));
            }
            (*fmt).flags |= ff::AVFMT_FLAG_FLUSH_PACKETS as i32;
            let r = ff::avformat_write_header(fmt, ptr::null_mut());
            if r < 0 {
                ff::avio_closep(&mut (*fmt).pb);
                ff::avformat_free_context(fmt);
                return Err(ffe("avformat_write_header", r));
            }
            Ok(Self { fmt, slots, pkt: ff::av_packet_alloc(), finished: false, bytes: 0 })
        }
    }

    pub fn write(&mut self, p: &EncodedPacket) -> Result<()> {
        let Some(slot) = self.slots.get_mut(&p.kind) else {
            return Ok(());
        };
        unsafe {
            let pkt = self.pkt;
            let r = ff::av_new_packet(pkt, p.data.len() as i32);
            if r < 0 {
                return Err(ffe("av_new_packet", r));
            }
            ptr::copy_nonoverlapping(p.data.as_ptr(), (*pkt).data, p.data.len());
            let mut dts = p.dts;
            let mut pts = p.pts;
            if let Some(prev) = slot.last_dts {
                if dts <= prev {
                    dts = prev + 1;
                    if pts < dts {
                        pts = dts;
                    }
                }
            }
            slot.last_dts = Some(dts);

            (*pkt).pts = pts;
            (*pkt).dts = dts;
            (*pkt).duration = p.duration;
            (*pkt).stream_index = slot.index;
            if p.keyframe {
                (*pkt).flags |= ff::AV_PKT_FLAG_KEY as i32;
            }
            ff::av_packet_rescale_ts(pkt, slot.src_tb, (*slot.stream).time_base);
            self.bytes += p.data.len() as u64;
            let r = ff::av_interleaved_write_frame(self.fmt, pkt);
            if r < 0 {
                return Err(ffe("av_interleaved_write_frame", r));
            }
            Ok(())
        }
    }

    /// Stores the marked moments (seconds, in order) as chapters. MKV accepts them until the file is closed.
    pub fn set_marks(&mut self, marks: &[f64], duration_secs: f64) {
        if !self.finished {
            unsafe { write_marks(self.fmt, marks, duration_secs) };
        }
    }

    pub fn finish(mut self) -> Result<()> {
        self.close()
    }

    fn close(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        unsafe {
            let r = ff::av_write_trailer(self.fmt);
            ff::avio_closep(&mut (*self.fmt).pb);
            ff::avformat_free_context(self.fmt);
            ff::av_packet_free(&mut self.pkt);
            if r < 0 {
                return Err(ffe("av_write_trailer", r));
            }
        }
        Ok(())
    }
}

impl Drop for MkvWriter {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// Gives an output file chapters for the marked moments (seconds, in order). MP4 needs them before its header.
///
/// # Safety
/// `ctx` must be a valid output context.
pub unsafe fn write_marks(ctx: *mut ff::AVFormatContext, marks: &[f64], duration_secs: f64) {
    if marks.is_empty() {
        return;
    }
    let ms = |secs: f64| (secs * 1000.0).round() as i64;
    // Other players expect the first chapter to begin with the video.
    let starts: Vec<i64> = std::iter::once(0).chain(marks.iter().map(|m| ms(*m))).collect();
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(ms(duration_secs));
        let title = if i == 0 { tr(Text::ChapterStart).to_string() } else { fill(Text::ChapterMark, &[&i]) };
        let ch = ff::add_chapter(ctx, ff::rational(1, 1000), *start, end);
        if let (false, Ok(k), Ok(v)) = (ch.is_null(), CString::new("title"), CString::new(title)) {
            ff::av_dict_set(&mut (*ch).metadata, k.as_ptr(), v.as_ptr(), 0);
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RemuxReport {
    pub packets_in: u64,
    pub packets_out: u64,
    pub duration_secs: f64,
}

/// Lossless stream-copy remux (`-c copy -movflags +faststart`) preserving all
/// video and Opus audio tracks (including track titles and `hvc1` tag) and the marked moments.
pub fn remux_to_mp4(src: &Path, dst: &Path) -> Result<RemuxReport> {
    remux_to_mp4_watched(src, dst, &mut |_| true)
}

/// The same; `watch` hears how many bytes of the original are done and stops the work with `false`.
pub fn remux_to_mp4_watched(src: &Path, dst: &Path, watch: &mut dyn FnMut(i64) -> bool) -> Result<RemuxReport> {
    unsafe {
        let csrc = cpath(src)?;
        let cdst = cpath(dst)?;
        let mut ifmt: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut ifmt, csrc.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 {
            return Err(ffe("avformat_open_input", r));
        }
        let guard_in = InGuard(&mut ifmt);
        let r = ff::avformat_find_stream_info(ifmt, ptr::null_mut());
        if r < 0 {
            drop(guard_in);
            return Err(ffe("avformat_find_stream_info", r));
        }

        let mut ofmt: *mut ff::AVFormatContext = ptr::null_mut();
        let mp4 = CString::new("mp4").unwrap();
        let r = ff::avformat_alloc_output_context2(&mut ofmt, ptr::null(), mp4.as_ptr(), cdst.as_ptr());
        if r < 0 || ofmt.is_null() {
            drop(guard_in);
            return Err(ffe("avformat_alloc_output_context2(mp4)", r));
        }

        let n = (*ifmt).nb_streams as usize;
        let mut map: Vec<i32> = vec![-1; n];
        let mut next = 0;
        for i in 0..n {
            let ist = *(*ifmt).streams.add(i);
            let ipar = (*ist).codecpar;
            let t = (*ipar).codec_type;
            if t != ff::AVMEDIA_TYPE_VIDEO as _ && t != ff::AVMEDIA_TYPE_AUDIO as _ {
                continue;
            }
            let ost = ff::avformat_new_stream(ofmt, ptr::null());
            ff::avcodec_parameters_copy((*ost).codecpar, ipar);
            (*(*ost).codecpar).codec_tag = if (*ipar).codec_id == ff::AV_CODEC_ID_HEVC as _ {
                u32::from_le_bytes(*b"hvc1")
            } else {
                0
            };
            // Preserve track title metadata if present.
            if !(*ist).metadata.is_null() {
                ff::av_dict_copy(&mut (*ost).metadata, (*ist).metadata, 0);
            }
            map[i] = next;
            next += 1;
        }
        ff::copy_chapters(ifmt, ofmt);
        if next == 0 {
            ff::avformat_free_context(ofmt);
            drop(guard_in);
            return Err(Error::msg("no audio/video streams to remux"));
        }

        let r = ff::avio_open(&mut (*ofmt).pb, cdst.as_ptr(), ff::AVIO_FLAG_WRITE as i32);
        if r < 0 {
            ff::avformat_free_context(ofmt);
            drop(guard_in);
            return Err(ffe("avio_open(mp4)", r));
        }
        let mut opts: *mut ff::AVDictionary = ptr::null_mut();
        let (k, v) = (CString::new("movflags").unwrap(), CString::new("+faststart").unwrap());
        ff::av_dict_set(&mut opts, k.as_ptr(), v.as_ptr(), 0);
        let r = ff::avformat_write_header(ofmt, &mut opts);
        ff::av_dict_free(&mut opts);
        if r < 0 {
            ff::avio_closep(&mut (*ofmt).pb);
            ff::avformat_free_context(ofmt);
            drop(guard_in);
            return Err(ffe("avformat_write_header(mp4)", r));
        }

        let mut pkt = ff::av_packet_alloc();
        let (mut pin, mut pout) = (0u64, 0u64);
        let mut last_ts_secs = 0.0f64;
        let mut last_dts: Vec<Option<i64>> = vec![None; next as usize];
        let mut stopped = false;
        let mut read_to = 0i64;
        loop {
            if pin % 256 == 0 && !watch(read_to) {
                stopped = true;
                break;
            }
            let r = ff::av_read_frame(ifmt, pkt);
            if r < 0 {
                break;
            }
            pin += 1;
            read_to = read_to.max((*pkt).pos);
            let si = (*pkt).stream_index as usize;
            if si >= n || map[si] < 0 {
                ff::av_packet_unref(pkt);
                continue;
            }
            let out_idx = map[si] as usize;
            let ist = *(*ifmt).streams.add(si);
            let ost = *(*ofmt).streams.add(out_idx);
            ff::av_packet_rescale_ts(pkt, (*ist).time_base, (*ost).time_base);
            if (*pkt).dts == ff::NOPTS {
                (*pkt).dts = if (*pkt).pts != ff::NOPTS {
                    (*pkt).pts
                } else {
                    last_dts[out_idx].map(|d| d + 1).unwrap_or(0)
                };
            }
            if (*pkt).pts == ff::NOPTS {
                (*pkt).pts = (*pkt).dts;
            }
            if let Some(prev) = last_dts[out_idx] {
                if (*pkt).dts <= prev {
                    (*pkt).dts = prev + 1;
                    if (*pkt).pts < (*pkt).dts {
                        (*pkt).pts = (*pkt).dts;
                    }
                }
            }
            last_dts[out_idx] = Some((*pkt).dts);
            (*pkt).stream_index = map[si];
            (*pkt).pos = -1;
            let tb = (*ost).time_base;
            if (*pkt).pts != ff::NOPTS && tb.den != 0 {
                last_ts_secs = last_ts_secs.max((*pkt).pts as f64 * tb.num as f64 / tb.den as f64);
            }
            let r = ff::av_interleaved_write_frame(ofmt, pkt);
            if r < 0 {
                ff::av_packet_free(&mut pkt);
                ff::avio_closep(&mut (*ofmt).pb);
                ff::avformat_free_context(ofmt);
                drop(guard_in);
                return Err(ffe("av_interleaved_write_frame(mp4)", r));
            }
            pout += 1;
        }
        ff::av_packet_free(&mut pkt);
        let r = ff::av_write_trailer(ofmt);
        ff::avio_closep(&mut (*ofmt).pb);
        ff::avformat_free_context(ofmt);
        drop(guard_in);
        if stopped {
            return Err(Error::msg("stopped"));
        }
        if r < 0 {
            return Err(ffe("av_write_trailer(mp4)", r));
        }
        Ok(RemuxReport { packets_in: pin, packets_out: pout, duration_secs: last_ts_secs })
    }
}

/// Split an Annex-B HEVC or H.264 byte buffer into NAL unit payloads (without start codes).
fn iter_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, i + 4));
                i += 4;
                continue;
            } else if data[i + 2] == 1 {
                starts.push((i, i + 3));
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    let mut nals = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let payload_start = starts[idx].1;
        let payload_end = if idx + 1 < starts.len() { starts[idx + 1].0 } else { data.len() };
        if payload_start < payload_end {
            nals.push(&data[payload_start..payload_end]);
        }
    }
    nals
}

/// Extract Annex-B parameter sets: VPS(32)+SPS(33)+PPS(34) for HEVC, or SPS(7)+PPS(8) for H.264.
pub fn extract_parameter_sets(codec: Codec, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for nal in iter_annexb_nals(data) {
        if nal.is_empty() {
            continue;
        }
        let keep = match codec {
            Codec::Hevc => {
                let ntype = (nal[0] >> 1) & 0x3F;
                ntype == 32 || ntype == 33 || ntype == 34
            }
            Codec::H264 => {
                let ntype = nal[0] & 0x1F;
                ntype == 7 || ntype == 8
            }
            Codec::Av1 => false,
        };
        if keep {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(nal);
        }
    }
    out
}

/// Returns true if an Annex-B packet already embeds VPS/SPS/PPS (HEVC) or SPS/PPS (H.264).
pub fn has_parameter_sets(codec: Codec, data: &[u8]) -> bool {
    let (mut has_vps, mut has_sps, mut has_pps) = (false, false, false);
    for nal in iter_annexb_nals(data) {
        if nal.is_empty() {
            continue;
        }
        match codec {
            Codec::Hevc => match (nal[0] >> 1) & 0x3F {
                32 => has_vps = true,
                33 => has_sps = true,
                34 => has_pps = true,
                _ => {}
            },
            Codec::H264 => match nal[0] & 0x1F {
                7 => has_sps = true,
                8 => has_pps = true,
                _ => {}
            },
            Codec::Av1 => return true,
        }
    }
    match codec {
        Codec::Hevc => has_vps && has_sps && has_pps,
        Codec::H264 => has_sps && has_pps,
        Codec::Av1 => true,
    }
}

/// Directly mux a GOP-aligned slice of RAM-buffered packets (Instant Replay)
/// into a `+faststart` MP4:
/// - Strictly starts on the first IDR video keyframe.
/// - Preserves & prepends HEVC VPS/SPS/PPS (or H.264 SPS/PPS) before the first IDR frame.
/// - Rebases video & audio PTS/DTS cleanly to start at 0 with exact A/V sync.
pub fn mux_packets_to_mp4(
    dst: &Path,
    video: &StreamParams,
    audio: &[AudioStreamParams],
    packets: &[EncodedPacket],
) -> Result<RemuxReport> {
    if packets.is_empty() {
        return Err(Error::msg(tr(Text::ReplayNotReady)));
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }

    // 1. Locate the first IDR video keyframe so the clip decodes cleanly from frame 0.
    let kf_idx = packets
        .iter()
        .position(|p| p.kind == StreamKind::Video && p.keyframe)
        .ok_or_else(|| Error::msg(tr(Text::ReplayNotReady)))?;
    let video_base_us = packets[kf_idx].pts_us;
    let video_base_pts = packets[kf_idx].pts;
    let video_base_dts = packets[kf_idx].dts;

    // 2. Preserve HEVC VPS/SPS/PPS (or H.264 SPS/PPS) from extradata or incoming keyframes.
    let mut param_sets = extract_parameter_sets(video.codec, &video.extradata);
    if param_sets.is_empty() {
        for p in packets.iter().filter(|p| p.kind == StreamKind::Video && p.keyframe) {
            param_sets = extract_parameter_sets(video.codec, &p.data);
            if !param_sets.is_empty() {
                break;
            }
        }
    }
    let mut eff_video = video.clone();
    if eff_video.extradata.is_empty() && !param_sets.is_empty() {
        eff_video.extradata = param_sets.clone();
    }

    // 3. Compute exact per-stream DTS base offsets aligned to `video_base_us` (starting at 0).
    let mut base_dts: HashMap<StreamKind, i64> = HashMap::new();
    base_dts.insert(StreamKind::Video, video_base_dts);
    let mut audio_rates: HashMap<StreamKind, i64> = HashMap::new();
    for a in audio {
        audio_rates.insert(a.kind, a.sample_rate as i64);
    }
    for p in packets {
        if p.kind == StreamKind::Video || p.pts_us + 20_000 < video_base_us {
            continue;
        }
        base_dts.entry(p.kind).or_insert_with(|| {
            let sr = *audio_rates.get(&p.kind).unwrap_or(&48_000);
            // With B-frames the first picture is shown a little after time 0; sound has to follow it.
            let shown_at_us = (video_base_pts - video_base_dts) as i128 * 1_000_000 * video.time_base.0 as i128
                / video.time_base.1 as i128;
            let ideal = ((video_base_us as i128 - shown_at_us) * sr as i128 / 1_000_000) as i64;
            // Never place the first written packet before 0.
            ideal.min(p.dts)
        });
    }

    unsafe {
        let cdst = cpath(dst)?;
        let mut ofmt: *mut ff::AVFormatContext = ptr::null_mut();
        let mp4 = CString::new("mp4").unwrap();
        let r = ff::avformat_alloc_output_context2(&mut ofmt, ptr::null(), mp4.as_ptr(), cdst.as_ptr());
        if r < 0 || ofmt.is_null() {
            return Err(ffe("avformat_alloc_output_context2(replay mp4)", r));
        }

        let mut slots = HashMap::new();
        let vstream = match add_video_stream(ofmt, &eff_video, true) {
            Ok(s) => s,
            Err(e) => {
                ff::avformat_free_context(ofmt);
                return Err(e);
            }
        };
        slots.insert(
            StreamKind::Video,
            StreamSlot {
                index: 0,
                stream: vstream,
                src_tb: ff::rational(eff_video.time_base.0, eff_video.time_base.1),
                last_dts: None,
            },
        );
        for (i, a) in audio.iter().enumerate() {
            if let Ok(s) = add_audio_stream(ofmt, a) {
                slots.insert(
                    a.kind,
                    StreamSlot {
                        index: (i + 1) as i32,
                        stream: s,
                        src_tb: ff::rational(a.time_base.0, a.time_base.1),
                        last_dts: None,
                    },
                );
            }
        }

        let r = ff::avio_open(&mut (*ofmt).pb, cdst.as_ptr(), ff::AVIO_FLAG_WRITE as i32);
        if r < 0 {
            ff::avformat_free_context(ofmt);
            return Err(ffe("avio_open(replay mp4)", r));
        }
        let mut opts: *mut ff::AVDictionary = ptr::null_mut();
        let (k, v) = (CString::new("movflags").unwrap(), CString::new("+faststart").unwrap());
        ff::av_dict_set(&mut opts, k.as_ptr(), v.as_ptr(), 0);
        let r = ff::avformat_write_header(ofmt, &mut opts);
        ff::av_dict_free(&mut opts);
        if r < 0 {
            ff::avio_closep(&mut (*ofmt).pb);
            ff::avformat_free_context(ofmt);
            let _ = std::fs::remove_file(dst);
            return Err(ffe("avformat_write_header(replay mp4)", r));
        }

        let mut pkt = ff::av_packet_alloc();
        let (mut pout, mut max_secs) = (0u64, 0.0f64);
        let mut wrote_first_video = false;
        let mut patched_idr = Vec::new();
        for (idx, p) in packets.iter().enumerate() {
            if p.kind == StreamKind::Video {
                if idx < kf_idx {
                    continue;
                }
                // Guard against any stray open-GOP B-frame with PTS earlier than our starting IDR.
                if p.pts < video_base_pts {
                    continue;
                }
            } else if p.pts_us + 20_000 < video_base_us {
                continue;
            }
            let Some(slot) = slots.get_mut(&p.kind) else {
                continue;
            };
            let base = *base_dts.get(&p.kind).unwrap_or(&0);
            let mut dts = (p.dts - base).max(0);
            let mut pts = (p.pts - base).max(dts);
            if let Some(prev) = slot.last_dts {
                if dts <= prev {
                    dts = prev + 1;
                    if pts < dts {
                        pts = dts;
                    }
                }
            }
            slot.last_dts = Some(dts);

            // Prepend VPS/SPS/PPS before the very first IDR frame if not already inline.
            let payload: &[u8] = if p.kind == StreamKind::Video && !wrote_first_video {
                wrote_first_video = true;
                if !param_sets.is_empty() && !has_parameter_sets(eff_video.codec, &p.data) {
                    patched_idr.clear();
                    patched_idr.reserve(param_sets.len() + p.data.len());
                    patched_idr.extend_from_slice(&param_sets);
                    patched_idr.extend_from_slice(&p.data);
                    &patched_idr
                } else {
                    &p.data
                }
            } else {
                &p.data
            };

            let r = ff::av_new_packet(pkt, payload.len() as i32);
            if r < 0 {
                continue;
            }
            ptr::copy_nonoverlapping(payload.as_ptr(), (*pkt).data, payload.len());
            (*pkt).pts = pts;
            (*pkt).dts = dts;
            (*pkt).duration = p.duration;
            (*pkt).stream_index = slot.index;
            if p.keyframe {
                (*pkt).flags |= ff::AV_PKT_FLAG_KEY as i32;
            }
            ff::av_packet_rescale_ts(pkt, slot.src_tb, (*slot.stream).time_base);
            let tb = (*slot.stream).time_base;
            if tb.den != 0 {
                max_secs = max_secs.max((*pkt).pts as f64 * tb.num as f64 / tb.den as f64);
            }
            let r = ff::av_interleaved_write_frame(ofmt, pkt);
            if r < 0 {
                ff::av_packet_unref(pkt);
                ff::av_packet_free(&mut pkt);
                ff::avio_closep(&mut (*ofmt).pb);
                ff::avformat_free_context(ofmt);
                let _ = std::fs::remove_file(dst);
                return Err(ffe("write replay packet", r));
            }
            pout += 1;
        }
        ff::av_packet_free(&mut pkt);
        let r = ff::av_write_trailer(ofmt);
        ff::avio_closep(&mut (*ofmt).pb);
        ff::avformat_free_context(ofmt);
        if r < 0 {
            let _ = std::fs::remove_file(dst);
            return Err(ffe("av_write_trailer(replay)", r));
        }
        if pout == 0 {
            let _ = std::fs::remove_file(dst);
            return Err(Error::msg(tr(Text::ReplayNotReady)));
        }
        Ok(RemuxReport { packets_in: pout, packets_out: pout, duration_secs: max_secs })
    }
}

struct InGuard(*mut *mut ff::AVFormatContext);
impl Drop for InGuard {
    fn drop(&mut self) {
        unsafe { ff::avformat_close_input(self.0) }
    }
}
