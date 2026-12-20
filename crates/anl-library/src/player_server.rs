//! Embedded local HTTP/1.1 media server for the built-in Video Player.
//!
//! - H.264 `.mp4` files: served natively with HTTP `206 Partial Content` byte-range seeking.
//! - HEVC / AV1 `.mp4` / `.mkv` files: streamed live in-memory via `libavcodec` +
//!   hardware `h264_nvenc` / `h264_amf` (fallback `libopenh264`) + `aac` into a
//!   Fragmented MP4 (`frag_keyframe+empty_moov+default_base_moof`) over chunked
//!   HTTP, supporting instant `?t=<seconds>` seeking with ZERO temp files on disk!

use crate::media::{
    copy_yuv_frame, cpath, probe_video_meta, read_marks, set_opt, AudioTranscoder, CodecCtx, FrameGuard, InFmt, PktGuard,
};
use anl_core::{Error, Result};
use anl_ffmpeg_sys as ff;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::ffi::{c_int, c_void, CString};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackSource {
    /// Base URL for `<video src>`. For transcoded HEVC/AV1 streams, append `&t=<sec>` to seek.
    pub url: String,
    /// `false` = native H.264 range streaming; `true` = live HEVC/AV1 -> H.264 fMP4 stream.
    pub live_transcode: bool,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    /// Moments marked while recording, in seconds.
    pub marks: Vec<f64>,
}

pub struct MediaServer {
    port: u16,
    token: String,
    files: Arc<Mutex<HashMap<String, PathBuf>>>,
}

impl MediaServer {
    pub fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(Error::Io)?;
        let port = listener.local_addr().map_err(Error::Io)?.port();

        let mut h = DefaultHasher::new();
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().hash(&mut h);
        std::process::id().hash(&mut h);
        let token = format!("{:016x}", h.finish());

        let files = Arc::new(Mutex::new(HashMap::<String, PathBuf>::new()));
        let files_bg = files.clone();
        let tok_bg = token.clone();

        std::thread::Builder::new()
            .name("anl-media-http".into())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let files_c = files_bg.clone();
                    let tok_c = tok_bg.clone();
                    std::thread::Builder::new()
                        .name("anl-media-conn".into())
                        .spawn(move || {
                            let _ = handle_connection(conn, &files_c, &tok_c);
                        })
                        .ok();
                }
            })
            .map_err(Error::Io)?;

        Ok(Self { port, token, files })
    }

    /// Register a validated recording path and return its playback descriptor.
    pub fn register(&self, path: &Path) -> PlaybackSource {
        let (dur, w, h, codec) = probe_video_meta(path);
        let mut hasher = DefaultHasher::new();
        path.display().to_string().hash(&mut hasher);
        let id = format!("{:016x}", hasher.finish());
        let mut map = self.files.lock().unwrap();
        if map.len() >= 128 && !map.contains_key(&id) {
            map.clear();
        }
        map.insert(id.clone(), path.to_path_buf());
        drop(map);

        let is_mp4 = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("mp4"))
            .unwrap_or(false);
        // Only direct-serve H.264 MP4; live-transcode HEVC, AV1, or MKV for universal WebView2 playback.
        let direct_h264 = is_mp4 && codec == "H.264";
        let url = if direct_h264 {
            format!("http://127.0.0.1:{}/raw/{id}?token={}", self.port, self.token)
        } else {
            format!("http://127.0.0.1:{}/stream/{id}?token={}", self.port, self.token)
        };
        PlaybackSource {
            url,
            live_transcode: !direct_h264,
            duration_secs: dur,
            width: w,
            height: h,
            codec,
            marks: read_marks(path),
        }
    }
}

fn handle_connection(mut stream: TcpStream, files: &Arc<Mutex<HashMap<String, PathBuf>>>, expected_token: &str) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];

    let mut range_hdr: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("range") {
                range_hdr = Some(v.trim().to_string());
            }
        }
    }

    let (path_part, query_part) = target.split_once('?').unwrap_or((target, ""));
    let mut token = "";
    let mut seek_secs = 0.0f64;
    for kv in query_part.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            if k == "token" {
                token = v;
            } else if k == "t" {
                seek_secs = v.parse::<f64>().unwrap_or(0.0).max(0.0);
            }
        }
    }
    if token != expected_token {
        stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }

    if let Some(id) = path_part.strip_prefix("/raw/") {
        let path_opt = files.lock().unwrap().get(id).cloned();
        let Some(fp) = path_opt else {
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        };
        serve_file_range(&mut stream, &fp, range_hdr.as_deref(), method == "HEAD")
    } else if let Some(id) = path_part.strip_prefix("/stream/") {
        let path_opt = files.lock().unwrap().get(id).cloned();
        let Some(fp) = path_opt else {
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        };
        if method == "HEAD" {
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
            )?;
            return Ok(());
        }
        stream_fmp4_h264(&mut stream, &fp, seek_secs)
    } else {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        Ok(())
    }
}

fn serve_file_range(stream: &mut TcpStream, path: &Path, range_hdr: Option<&str>, head_only: bool) -> std::io::Result<()> {
    let mut f = File::open(path)?;
    let total = f.metadata()?.len();
    let (start, end, partial) = if let Some(r) = range_hdr.and_then(|s| s.strip_prefix("bytes=")) {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        let s = a.trim().parse::<u64>().unwrap_or(0).min(total.saturating_sub(1));
        let e = if b.trim().is_empty() {
            total.saturating_sub(1)
        } else {
            b.trim().parse::<u64>().unwrap_or(total.saturating_sub(1)).min(total.saturating_sub(1))
        };
        (s, e.max(s), true)
    } else {
        (0, total.saturating_sub(1), false)
    };
    let len = if total == 0 { 0 } else { end - start + 1 };

    let header = if partial {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        )
    };
    stream.write_all(header.as_bytes())?;
    if head_only || len == 0 {
        return Ok(());
    }
    f.seek(SeekFrom::Start(start))?;
    let mut rem = len;
    let mut buf = [0u8; 64 * 1024];
    while rem > 0 {
        let want = (rem as usize).min(buf.len());
        let n = f.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        rem -= n as u64;
    }
    Ok(())
}

// ─────────────────────────── Live In-Memory HEVC/AV1 -> H.264 fMP4 Stream ───────────────────────────

struct ChunkedSink<'a> {
    stream: &'a mut TcpStream,
    broken: bool,
}

unsafe extern "C" fn avio_write_chunked(opaque: *mut c_void, buf: *const u8, buf_size: c_int) -> c_int {
    let sink = &mut *(opaque as *mut ChunkedSink);
    if sink.broken || buf_size <= 0 {
        return ff::AVERROR_EOF_CODE;
    }
    let slice = std::slice::from_raw_parts(buf, buf_size as usize);
    let hdr = format!("{:x}\r\n", slice.len());
    if sink.stream.write_all(hdr.as_bytes()).is_err()
        || sink.stream.write_all(slice).is_err()
        || sink.stream.write_all(b"\r\n").is_err()
    {
        sink.broken = true;
        return ff::AVERROR_EOF_CODE;
    }
    buf_size
}

unsafe fn open_preview_h264_encoder(w: i32, h: i32, fps: i32) -> Result<(CodecCtx, i32)> {
    let candidates: &[(&str, i32)] = &[
        ("h264_nvenc", ff::AV_PIX_FMT_NV12 as i32),
        ("h264_amf", ff::AV_PIX_FMT_NV12 as i32),
        ("libopenh264", ff::AV_PIX_FMT_YUV420P as i32),
    ];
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
        (*ctx.0).gop_size = fps.clamp(15, 60); // 1s fragments for rapid playback start
        (*ctx.0).max_b_frames = 0; // zero latency, instant fMP4 start
        (*ctx.0).color_range = ff::AVCOL_RANGE_MPEG as _;
        (*ctx.0).colorspace = ff::AVCOL_SPC_BT709 as _;
        (*ctx.0).color_primaries = ff::AVCOL_PRI_BT709 as _;
        (*ctx.0).color_trc = ff::AVCOL_TRC_BT709 as _;
        (*ctx.0).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;

        let p = (*ctx.0).priv_data;
        match name {
            "h264_nvenc" => {
                set_opt(p, "preset", "p2"); // blazing fast (~600+ FPS on RTX 3050)
                set_opt(p, "tune", "ll");
                set_opt(p, "rc", "vbr");
                set_opt(p, "cq", "24");
                (*ctx.0).bit_rate = 0;
            }
            "h264_amf" => {
                set_opt(p, "quality", "speed");
                set_opt(p, "rc", "cqp");
                set_opt(p, "qp_i", "25");
                set_opt(p, "qp_p", "27");
            }
            "libopenh264" => {
                (*ctx.0).bit_rate = 5_000_000;
            }
            _ => {}
        }
        if ff::avcodec_open2(ctx.0, enc, ptr::null_mut()) >= 0 {
            return Ok((ctx, pix_fmt));
        }
    }
    Err(Error::msg(anl_core::i18n::tr(anl_core::i18n::Text::PreviewFailed)))
}

fn stream_fmp4_h264(stream: &mut TcpStream, path: &Path, seek_secs: f64) -> std::io::Result<()> {
    let Ok(csrc) = cpath(path) else { return Ok(()) };

    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
    )?;

    let mut sink = ChunkedSink { stream, broken: false };

    unsafe {
        let mut raw_in: *mut ff::AVFormatContext = ptr::null_mut();
        if ff::avformat_open_input(&mut raw_in, csrc.as_ptr(), ptr::null(), ptr::null_mut()) < 0 || raw_in.is_null() {
            return Ok(());
        }
        let ifmt = InFmt(raw_in);
        if ff::avformat_find_stream_info(ifmt.0, ptr::null_mut()) < 0 {
            return Ok(());
        }

        let mut ofmt: *mut ff::AVFormatContext = ptr::null_mut();
        let mp4 = CString::new("mp4").unwrap();
        if ff::avformat_alloc_output_context2(&mut ofmt, ptr::null(), mp4.as_ptr(), ptr::null()) < 0 || ofmt.is_null() {
            return Ok(());
        }

        // Custom AVIO writing chunked HTTP straight into TcpStream (zero disk I/O).
        const AVIO_BUF: usize = 64 * 1024;
        let avio_buf = ff::av_malloc(AVIO_BUF) as *mut u8;
        let avio = ff::avio_alloc_context(
            avio_buf,
            AVIO_BUF as c_int,
            1,
            &mut sink as *mut ChunkedSink as *mut c_void,
            None,
            Some(avio_write_chunked),
            None,
        );
        if avio.is_null() {
            ff::av_free(avio_buf as *mut c_void);
            ff::avformat_free_context(ofmt);
            return Ok(());
        }
        (*ofmt).pb = avio;
        (*ofmt).flags |= ff::AVFMT_FLAG_CUSTOM_IO as i32;

        let mut v_in_idx = -1i32;
        let mut v_dec: Option<CodecCtx> = None;
        let mut v_enc: Option<CodecCtx> = None;
        let mut v_enc_fmt = ff::AV_PIX_FMT_NV12 as i32;
        let mut v_out_idx = 0i32;
        let mut a_in_idx = -1i32;
        let mut a_trans: Option<AudioTranscoder> = None;

        for i in 0..(*ifmt.0).nb_streams as usize {
            let ist = *(*ifmt.0).streams.add(i);
            let ipar = (*ist).codecpar;
            if (*ipar).codec_type == ff::AVMEDIA_TYPE_VIDEO as _ && v_in_idx < 0 {
                let dec_c = ff::avcodec_find_decoder((*ipar).codec_id);
                if dec_c.is_null() {
                    break;
                }
                let dc = CodecCtx(ff::avcodec_alloc_context3(dec_c));
                ff::avcodec_parameters_to_context(dc.0, ipar);
                (*dc.0).thread_count = 4;
                if ff::avcodec_open2(dc.0, dec_c, ptr::null_mut()) < 0 {
                    break;
                }
                let fps = if (*ist).avg_frame_rate.den > 0 && (*ist).avg_frame_rate.num > 0 {
                    ((*ist).avg_frame_rate.num / (*ist).avg_frame_rate.den).clamp(15, 240)
                } else {
                    60
                };
                let Ok((ec, fmt_out)) = open_preview_h264_encoder((*ipar).width & !1, (*ipar).height & !1, fps) else {
                    break;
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
            } else if (*ipar).codec_type == ff::AVMEDIA_TYPE_AUDIO as _ && a_in_idx < 0 {
                let ost = ff::avformat_new_stream(ofmt, ptr::null());
                if let Ok(at) = AudioTranscoder::new(ipar, ost, (*ost).index) {
                    a_in_idx = i as i32;
                    a_trans = Some(at);
                }
            }
        }

        let Some(v_dec) = v_dec else {
            cleanup_custom_io(ofmt);
            return Ok(());
        };
        let Some(v_enc) = v_enc else {
            cleanup_custom_io(ofmt);
            return Ok(());
        };

        // Decoding can only begin at a keyframe, up to a few seconds earlier; what lies before the
        // wanted position is decoded but not sent, so the picture matches the time shown.
        let mut seek_secs = seek_secs;
        let v_len = *(*ifmt.0).streams.add(v_in_idx as usize);
        if (*v_len).duration > 0 && (*v_len).time_base.den > 0 {
            let len = (*v_len).duration as f64 * (*v_len).time_base.num as f64 / (*v_len).time_base.den as f64;
            seek_secs = seek_secs.min((len - 0.5).max(0.0));
        }
        if seek_secs > 0.05 {
            let ts = (seek_secs * ff::AV_TIME_BASE as f64) as i64;
            let _ = ff::av_seek_frame(ifmt.0, -1, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
        }

        let mut opts: *mut ff::AVDictionary = ptr::null_mut();
        let (mk, mv) = (
            CString::new("movflags").unwrap(),
            CString::new("frag_keyframe+empty_moov+default_base_moof").unwrap(),
        );
        ff::av_dict_set(&mut opts, mk.as_ptr(), mv.as_ptr(), 0);
        let hdr_ok = ff::avformat_write_header(ofmt, &mut opts) >= 0;
        ff::av_dict_free(&mut opts);
        if !hdr_ok {
            cleanup_custom_io(ofmt);
            return Ok(());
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
        let mut base_v_pts: Option<i64> = None;
        let mut last_v_dts: Option<i64> = None;

        let mut eof = false;
        while !sink.broken && !eof {
            eof = ff::av_read_frame(ifmt.0, in_pkt.0) < 0;
            // At the end the decoder still holds the last few pictures.
            let (si, data) = if eof { (v_in_idx, ptr::null()) } else { ((*in_pkt.0).stream_index, in_pkt.0 as *const _) };
            if si == v_in_idx {
                if ff::avcodec_send_packet(v_dec.0, data) >= 0 {
                    while !sink.broken && ff::avcodec_receive_frame(v_dec.0, dec_frame.0) == 0 {
                        let raw_pts = ff::av_rescale_q((*dec_frame.0).pts, (*v_ist).time_base, (*v_enc.0).time_base);
                        if base_v_pts.is_none() && (raw_pts + 1) < (seek_secs * 90_000.0) as i64 {
                            ff::av_frame_unref(dec_frame.0);
                            continue;
                        }
                        let base = *base_v_pts.get_or_insert(raw_pts);
                        let pts = (raw_pts - base).max(0);
                        ff::av_frame_make_writable(conv_frame.0);
                        copy_yuv_frame(dec_frame.0, conv_frame.0, v_enc_fmt);
                        (*conv_frame.0).pts = pts;
                        (*conv_frame.0).pict_type = ff::AV_PICTURE_TYPE_NONE as _;
                        if ff::avcodec_send_frame(v_enc.0, conv_frame.0) >= 0 {
                            while !sink.broken && ff::avcodec_receive_packet(v_enc.0, out_pkt.0) == 0 {
                                ff::av_packet_rescale_ts(out_pkt.0, (*v_enc.0).time_base, (*v_ost).time_base);
                                if (*out_pkt.0).dts == ff::NOPTS {
                                    (*out_pkt.0).dts = (*out_pkt.0).pts;
                                }
                                if let Some(prev) = last_v_dts {
                                    if (*out_pkt.0).dts <= prev {
                                        (*out_pkt.0).dts = prev + 1;
                                        if (*out_pkt.0).pts < (*out_pkt.0).dts {
                                            (*out_pkt.0).pts = (*out_pkt.0).dts;
                                        }
                                    }
                                }
                                last_v_dts = Some((*out_pkt.0).dts);
                                (*out_pkt.0).stream_index = v_out_idx;
                                if ff::av_interleaved_write_frame(ofmt, out_pkt.0) < 0 {
                                    ff::av_packet_unref(out_pkt.0);
                                    sink.broken = true;
                                    break;
                                }
                            }
                        }
                        ff::av_frame_unref(dec_frame.0);
                    }
                }
            } else if si == a_in_idx {
                if let Some(at) = a_trans.as_mut() {
                    let tb = (*(*(*ifmt.0).streams.add(si as usize))).time_base;
                    let heard_at = (*in_pkt.0).pts as f64 * tb.num as f64 / tb.den.max(1) as f64;
                    if ff::avcodec_send_packet(at.dec.0, in_pkt.0) >= 0 {
                        while !sink.broken && ff::avcodec_receive_frame(at.dec.0, dec_frame.0) == 0 {
                            if heard_at + 0.01 >= seek_secs {
                                at.push_decoded(dec_frame.0);
                            }
                            ff::av_frame_unref(dec_frame.0);
                        }
                        if at.encode_available(ofmt, out_pkt.0, false).is_err() {
                            sink.broken = true;
                        }
                    }
                }
            }
            ff::av_packet_unref(in_pkt.0);
        }

        if !sink.broken {
            let _ = ff::avcodec_send_frame(v_enc.0, ptr::null());
            while !sink.broken && ff::avcodec_receive_packet(v_enc.0, out_pkt.0) == 0 {
                ff::av_packet_rescale_ts(out_pkt.0, (*v_enc.0).time_base, (*v_ost).time_base);
                (*out_pkt.0).stream_index = v_out_idx;
                let _ = ff::av_interleaved_write_frame(ofmt, out_pkt.0);
            }
            if let Some(at) = a_trans.as_mut() {
                let _ = at.encode_available(ofmt, out_pkt.0, true);
            }
            let _ = ff::av_write_trailer(ofmt);
        }

        cleanup_custom_io(ofmt);
    }

    if !sink.broken {
        let _ = sink.stream.write_all(b"0\r\n\r\n");
    }
    Ok(())
}

unsafe fn cleanup_custom_io(ofmt: *mut ff::AVFormatContext) {
    if !(*ofmt).pb.is_null() {
        let mut pb = (*ofmt).pb;
        (*ofmt).pb = ptr::null_mut();
        ff::av_freep(&mut (*pb).buffer as *mut *mut u8 as *mut c_void);
        ff::avio_context_free(&mut pb);
    }
    ff::avformat_free_context(ofmt);
}
