//! Whole ways through the library with real video files. Every picture of a test video is as
//! bright as its number says, so each result can be checked for the exact moment it shows.

use crate::jobs::{Job, JobKind, Jobs};
use crate::media::{cpath, probe_video_meta, read_marks, InFmt, Look, Output, PktGuard, VideoWriter};
use crate::picture::{fill_black, new_frame, VideoSource};
use crate::render::{Clip, Crop, EditPlan, Quality};
use crate::sound::{AacWriter, TrackReader, RATE};
use crate::*;
use anl_ffmpeg_sys as ff;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant, SystemTime};

const FPS: i64 = 30;
/// The brightness starts again after this many pictures.
const LEVELS: i64 = 40;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("anl-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn level(n: i64) -> u8 {
    (30 + (n % LEVELS) * 5) as u8
}

/// The left half is as bright as the picture's number, the right half is dark. Track 1 has a
/// 400 Hz tone, tracks 2 and 3 have 800 and 1600 Hz.
fn make(path: &Path, secs: i64, w: usize, h: usize, tracks: usize, marks: &[f64]) {
    unsafe {
        let mut out = Output::file(path).unwrap();
        let mut video = VideoWriter::new(&out, Look::Good, w as i32, h as i32, FPS as i32).unwrap();
        let mut audio: Vec<AacWriter> = (0..tracks)
            .map(|_| AacWriter::new(ff::avformat_new_stream(out.ctx, ptr::null()), RATE as i32).unwrap())
            .collect();
        anl_mux::write_marks(out.ctx, marks, secs as f64);
        out.begin().unwrap();
        let f = new_frame(w, h, ff::AV_PIX_FMT_YUV420P as i32).unwrap();
        for n in 0..secs * FPS {
            fill_black(f.0);
            for y in 0..h {
                ptr::write_bytes((*f.0).data[0].add(y * (*f.0).linesize[0] as usize), level(n), w / 2);
            }
            video.push(&out, f.0, n * 90_000 / FPS).unwrap();
            for (i, a) in audio.iter_mut().enumerate() {
                let hz = 400.0 * (1 << i) as f64;
                let part = RATE / FPS;
                let s: Vec<f32> = (n * part..(n + 1) * part)
                    .map(|k| (k as f64 * hz * std::f64::consts::TAU / RATE as f64).sin() as f32 * 0.4)
                    .collect();
                a.push(&s, &s);
                a.write(out.ctx, out.pkt.0, false).unwrap();
            }
        }
        video.finish(&out).unwrap();
        for a in &mut audio {
            a.write(out.ctx, out.pkt.0, true).unwrap();
        }
        out.finish().unwrap();
    }
}

/// Copies a video into an MKV that is never closed, like a recording during a power cut.
fn cut_off(src: &Path, dst: &Path) {
    unsafe {
        let mut raw = ptr::null_mut();
        assert!(ff::avformat_open_input(&mut raw, cpath(src).unwrap().as_ptr(), ptr::null(), ptr::null_mut()) >= 0);
        let input = InFmt(raw);
        ff::avformat_find_stream_info(input.0, ptr::null_mut());
        let mut out: *mut ff::AVFormatContext = ptr::null_mut();
        let name = cpath(dst).unwrap();
        assert!(ff::avformat_alloc_output_context2(&mut out, ptr::null(), c"matroska".as_ptr(), name.as_ptr()) >= 0);
        for i in 0..(*input.0).nb_streams as usize {
            let st = ff::avformat_new_stream(out, ptr::null());
            ff::avcodec_parameters_copy((*st).codecpar, (*(*(*input.0).streams.add(i))).codecpar);
            (*(*st).codecpar).codec_tag = 0;
        }
        assert!(ff::avio_open(&mut (*out).pb, name.as_ptr(), ff::AVIO_FLAG_WRITE as i32) >= 0);
        assert!(ff::avformat_write_header(out, ptr::null_mut()) >= 0);
        let pkt = PktGuard(ff::av_packet_alloc());
        while ff::av_read_frame(input.0, pkt.0) >= 0 {
            let i = (*pkt.0).stream_index as usize;
            let (a, b) = ((*(*(*input.0).streams.add(i))).time_base, (*(*(*out).streams.add(i))).time_base);
            ff::av_packet_rescale_ts(pkt.0, a, b);
            ff::av_interleaved_write_frame(out, pkt.0);
        }
        ff::av_interleaved_write_frame(out, ptr::null_mut());
        ff::av_write_frame(out, ptr::null_mut());
        ff::avio_closep(&mut (*out).pb);
        ff::avformat_free_context(out);
    }
}

/// Which picture is shown at `t`, counted from the last time the brightness started again.
fn number_at(v: &mut VideoSource, t: f64, x: usize) -> i64 {
    unsafe {
        let f = v.frame_at(t).expect("a picture");
        let y = (*f).height as usize / 2;
        let l = *(*f).data[0].add(y * (*f).linesize[0] as usize + x) as f64;
        ((l - 30.0) / 5.0).round() as i64
    }
}

fn close(a: i64, b: i64) -> bool {
    let d = (a - b).rem_euclid(LEVELS);
    d <= 1 || d >= LEVELS - 1
}

fn heard(path: &Path, from: f64, track: usize) -> (f64, f32) {
    let mut t = TrackReader::open(path, track).unwrap();
    let n = RATE as usize / 4;
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    t.mix_into((from * RATE as f64) as i64, 1.0, &mut l, &mut r);
    let ups = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    (ups as f64 * 4.0, l.iter().fold(0.0, |p, v| v.abs().max(p)))
}

fn clip(path: &Path, start: f64, end: f64, speed: f64) -> Clip {
    Clip { path: path.into(), start, end, speed, volume: 1.0 }
}

fn plan(clips: Vec<Clip>, w: u32, h: u32) -> EditPlan {
    let first = clips[0].path.clone();
    EditPlan { clips, ..EditPlan::whole(&first, w, h) }
}

#[test]
fn every_moment_shows_its_own_picture() {
    let dir = Folder::new("moments");
    let a = dir.0.join("a.mp4");
    make(&a, 9, 320, 180, 1, &[]);
    let mut v = VideoSource::open(&a, false).unwrap();
    // Forwards, backwards, over long distances, to the end and past it.
    for t in [0.0, 0.5, 0.534, 3.0, 2.9, 8.9, 0.1, 5.05, 5.1, 7.7, 1.0, 8.96, 12.0, 4.0] {
        let n = ((t as f64).min(8.99) * FPS as f64 + 0.05) as i64;
        let seen = number_at(&mut v, t, 60);
        assert_eq!(seen, n % LEVELS, "at {t}");
    }
}

#[test]
fn an_edit_shows_and_plays_exactly_what_was_planned() {
    let dir = Folder::new("edit");
    let (a, b) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"));
    make(&a, 8, 320, 180, 3, &[1.0, 5.5]);
    make(&b, 3, 180, 320, 0, &[]);
    let jobs = Jobs::default();
    // 1 s as it is, 1 s in slow motion, 2 s twice as fast, 1 s of an upright video without sound.
    let clips = vec![clip(&a, 2.5, 3.5, 1.0), clip(&a, 0.5, 1.5, 0.5), clip(&a, 5.0, 7.0, 2.0), clip(&b, 1.0, 2.0, 1.0)];
    let p = EditPlan { quality: Quality::Best, ..plan(clips, 320, 180) };
    let made = export_edit(&jobs, p, false).unwrap().unwrap();
    assert!(made.output_path.ends_with("a_edit.mp4"), "{}", made.output_path);
    let e = PathBuf::from(&made.output_path);
    let meta = probe_video_meta(&e);
    assert!((meta.duration_secs - 5.0).abs() < 0.06, "{}", meta.duration_secs);
    assert_eq!((meta.width, meta.height, meta.fps, meta.audio_tracks), (320, 180, 30, 1));

    let mut v = VideoSource::open(&e, false).unwrap();
    for (t, source) in [(0.0, 2.5), (0.7, 3.2), (0.96, 3.46), (1.5, 0.75), (2.9, 1.45), (3.5, 6.0), (3.9, 6.8)] {
        let (seen, n) = (number_at(&mut v, t, 60), (source * FPS as f64) as i64 % LEVELS);
        assert!(close(seen, n), "at {t}: {seen} instead of {n}");
    }
    // The upright video stands in the middle, with black beside it.
    assert!(number_at(&mut v, 4.5, 20) < -1);
    assert!(close(number_at(&mut v, 4.5, 125), (1.5 * FPS as f64) as i64 % LEVELS));

    // Speed changes the pictures but not the pitch.
    for t in [0.3, 1.4, 3.3] {
        let (hz, loud) = heard(&e, t, 0);
        assert!((hz - 400.0).abs() < 24.0 && loud > 0.3, "at {t}: {hz} Hz, {loud}");
    }
    assert!(heard(&e, 4.4, 0).1 < 0.01, "the upright video has no sound");
    // Marked at 1.0 and 5.5: in slow motion after 1 s, and in the fast part.
    let marks = read_marks(&e);
    assert!(marks.len() == 2 && (marks[0] - 2.0).abs() < 0.01 && (marks[1] - 3.25).abs() < 0.01, "{marks:?}");
}

#[test]
fn crop_tracks_and_fades_reach_the_finished_video() {
    let dir = Folder::new("looks");
    let a = dir.0.join("a.mp4");
    make(&a, 4, 320, 180, 3, &[]);
    let p = EditPlan {
        // Only the dark right half.
        crop: Some(Crop { x: 0.5, y: 0.0, w: 0.5, h: 1.0 }),
        track_volumes: vec![0.0, 1.0],
        fade_in: 1.0,
        ..plan(vec![clip(&a, 0.0, 4.0, 1.0)], 160, 180)
    };
    let e = PathBuf::from(export_edit(&Jobs::default(), p, false).unwrap().unwrap().output_path);
    let mut v = VideoSource::open(&e, false).unwrap();
    assert!(number_at(&mut v, 2.0, 30) < -1);
    let (hz, loud) = heard(&e, 2.0, 0);
    assert!((hz - 1600.0).abs() < 30.0 && loud > 0.3, "{hz} Hz, {loud}");
    assert!(heard(&e, 0.0, 0).1 < 0.15, "fades in");
}

#[test]
fn the_quick_cut_keeps_everything_and_starts_at_most_two_seconds_early() {
    let dir = Folder::new("quick");
    let a = dir.0.join("a.mp4");
    make(&a, 12, 320, 180, 3, &[9.0]);
    let p = plan(vec![clip(&a, 3.0, 5.0, 1.0), clip(&a, 8.5, 10.0, 1.0)], 320, 180);
    let e = PathBuf::from(export_edit(&Jobs::default(), p, true).unwrap().unwrap().output_path);
    let meta = probe_video_meta(&e);
    // Complete pictures stand at 2 and 8 seconds.
    assert!((meta.duration_secs - 5.0).abs() < 0.12, "{}", meta.duration_secs);
    assert_eq!(meta.audio_tracks, 3);
    let mut v = VideoSource::open(&e, false).unwrap();
    for (t, source) in [(0.0, 2.0), (1.0, 3.0), (2.9, 4.9), (3.5, 8.5), (4.8, 9.8)] {
        let (seen, n) = (number_at(&mut v, t, 60), (source * FPS as f64) as i64 % LEVELS);
        assert!(close(seen, n), "at {t}: {seen} instead of {n}");
    }
    assert!((heard(&e, 1.0, 1).0 - 800.0).abs() < 24.0);
    let marks = read_marks(&e);
    assert!(marks.len() == 1 && (marks[0] - 4.0).abs() < 0.1, "{marks:?}");
}

#[test]
fn a_recording_that_was_cut_off_is_repaired() {
    let dir = Folder::new("repair");
    let sub = dir.0.join("Game");
    std::fs::create_dir_all(&sub).unwrap();
    let whole = dir.0.join("whole.mp4");
    make(&whole, 6, 320, 180, 3, &[]);
    let (mkv, busy) = (sub.join("r.mkv"), dir.0.join("busy.mkv"));
    cut_off(&whole, &mkv);
    assert_eq!(probe_video_meta(&mkv).duration_secs, 0.0, "the test file must have the fault");
    std::fs::write(dir.0.join("x_h264.mp4.part"), b"half").unwrap();
    remove_leftovers(&dir.0);
    assert!(!dir.0.join("x_h264.mp4.part").exists());

    let now = SystemTime::now() + Duration::from_secs(1);
    std::fs::File::open(&mkv).unwrap();
    assert_eq!(unfinished(&dir.0, now), vec![mkv.clone()]);
    // A recording that began after the start of the app is not touched.
    cut_off(&whole, &busy);
    std::fs::OpenOptions::new().write(true).open(&busy).unwrap().set_modified(now + Duration::from_secs(5)).unwrap();
    assert_eq!(unfinished(&dir.0, now), vec![mkv.clone()]);

    let time = std::fs::metadata(&mkv).unwrap().modified().unwrap();
    let mp4 = repair(&Jobs::default(), &mkv, false).unwrap().unwrap();
    let meta = probe_video_meta(&mp4);
    assert!((meta.duration_secs - 6.0).abs() < 0.1 && meta.audio_tracks == 3, "{meta:?}");
    assert!(!mkv.exists());
    assert_eq!(std::fs::metadata(&mp4).unwrap().modified().unwrap(), time);
    let mut v = VideoSource::open(&mp4, false).unwrap();
    assert!(close(number_at(&mut v, 4.0, 60), 4 * FPS % LEVELS));
    assert!(unfinished(&dir.0, now).is_empty());
}

/// Asks the media server; returns the head of the answer and what followed.
fn ask(url: &str, more: &str) -> (String, TcpStream, Vec<u8>) {
    let (host, path) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "GET /{path}{more} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
        if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            let body = got.split_off(end + 4);
            return (String::from_utf8(got).unwrap(), s, body);
        }
        assert!(n > 0, "no answer");
    }
}

fn whole_answer(url: &str, more: &str) -> Vec<u8> {
    let (head, mut s, mut body) = ask(url, more);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    s.read_to_end(&mut body).unwrap();
    body
}

#[test]
fn the_server_gives_pictures_loudness_and_edits() {
    let dir = Folder::new("server");
    let a = dir.0.join("a.mp4");
    make(&a, 6, 640, 360, 1, &[]);
    let server = MediaServer::start().unwrap();
    let src = server.register(&a);
    assert_eq!((src.fps, src.audio_tracks, src.live_transcode), (30, 1, false));

    let pic = whole_answer(&src.frame_url, "&t=3&h=90");
    assert!(pic.starts_with(&[0xFF, 0xD8]) && pic.ends_with(&[0xFF, 0xD9]), "a JPEG");
    let wave = String::from_utf8_lossy(&whole_answer(&src.wave_url, "&n=16")).into_owned();
    assert!(wave.starts_with("10\r\n"), "16 steps in one piece");

    let p = plan(vec![clip(&a, 1.0, 2.0, 1.0), clip(&a, 4.0, 5.0, 1.0)], 640, 360).checked().unwrap();
    let e = server.preview(p.clone());
    assert_eq!(e.stream_url, server.preview(p).stream_url, "the same edit keeps its address");
    assert_eq!(e.duration_secs, 2.0);
    assert!(whole_answer(&e.still_url, "&t=1.5&h=180").starts_with(&[0xFF, 0xD8]));
    let film = whole_answer(&e.stream_url, "&t=0.5");
    assert!(film.windows(4).any(|w| w == b"moov") && film.windows(4).any(|w| w == b"mdat"));
    assert!(ask(&src.frame_url.replace("token=", "token=0"), "").0.contains("403"));
}

#[test]
fn a_video_can_be_deleted_while_it_is_played_and_copied() {
    let dir = Folder::new("delete");
    let (a, mkv) = (dir.0.join("a.mp4"), dir.0.join("a.mkv"));
    make(&a, 60, 640, 360, 2, &[]);
    cut_off(&a, &mkv);
    let server = MediaServer::start().unwrap();
    let jobs = Jobs::default();
    let src = server.register(&mkv);
    assert!(src.live_transcode);
    // A player that has stopped reading holds the video open.
    let (head, _player, _) = ask(&src.url, "&t=0");
    assert!(head.contains("200 OK"));
    whole_answer(&src.frame_url, "&t=1&h=90");
    std::thread::scope(|s| {
        let copy = s.spawn(|| make_copy(&jobs, &mkv, CopyKind::Small));
        let end = Instant::now() + Duration::from_secs(10);
        while jobs.list().first().is_none_or(|j| j.progress <= 0.0) {
            assert!(Instant::now() < end && !copy.is_finished(), "the copy should be running");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(jobs.list()[0].kind, JobKind::Small);
        let began = Instant::now();
        jobs.stop_using(&mkv, Duration::from_secs(10));
        server.release(&mkv);
        std::fs::remove_file(&mkv).expect("nothing holds the video any more");
        assert!(began.elapsed() < Duration::from_secs(6), "{:?}", began.elapsed());
        assert!(copy.join().unwrap().unwrap().is_none(), "stopped, not failed");
    });
    assert!(!dir.0.join("a_compact_av1.mp4").exists() && !dir.0.join("a_compact_av1.mp4.part").exists());
    assert!(ask(&src.frame_url, "&t=1").0.contains("404"));
}

#[test]
fn copies_keep_length_and_tracks() {
    let dir = Folder::new("copies");
    let a = dir.0.join("a.mp4");
    make(&a, 3, 320, 180, 3, &[1.5]);
    for (kind, codec) in [(CopyKind::Share, "H.264"), (CopyKind::Small, "AV1")] {
        let made = make_copy(&Jobs::default(), &a, kind).unwrap().unwrap();
        let p = PathBuf::from(&made.output_path);
        let meta = probe_video_meta(&p);
        assert_eq!((meta.codec.as_str(), meta.audio_tracks), (codec, 3));
        assert!((meta.duration_secs - 3.0).abs() < 0.12, "{}", meta.duration_secs);
        assert_eq!(read_marks(&p).len(), 1);
        let mut v = VideoSource::open(&p, false).unwrap();
        assert!(close(number_at(&mut v, 2.0, 60), 2 * FPS % LEVELS));
    }
    assert!(Job::hidden().go_on().is_ok());
}
