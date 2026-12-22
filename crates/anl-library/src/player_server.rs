//! Embedded local HTTP/1.1 media server for the built-in player and the editor.
//!
//! - `/raw/{id}`: the file itself with HTTP `206 Partial Content` byte ranges. The web view plays
//!   H.264 MP4 this way, and jumps in it as fast as the disk allows.
//! - `/stream/{id}?t=`: HEVC, AV1 and MKV, turned into H.264 while they are being watched.
//! - `/frame/{id}?t=&h=`: a small picture near a moment, for the time bar and the film strip.
//! - `/wave/{id}?n=`: how loud the sound is along the video, one byte per step.
//! - `/edit/{plan}/stream?t=` and `/edit/{plan}/still?t=&h=`: an edit, moving or as one picture.

use crate::jobs::same_file;
use crate::media::{probe_video_meta, read_marks};
use crate::picture::{jpeg, small_jpeg, VideoSource};
use crate::render::{self, EditPlan, Renderer};
use crate::sound::{TrackReader, RATE};
use anl_core::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Videos nobody asked for in this long are closed again.
const IDLE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackSource {
    /// Base URL for `<video src>`. For live streams, append `&t=<sec>` to seek.
    pub url: String,
    /// `false` = the file itself; `true` = turned into H.264 while it plays.
    pub live_transcode: bool,
    /// The file itself, for web views that can play HEVC.
    pub raw_url: String,
    /// Small pictures: append `&t=<sec>&h=<pixels>`.
    pub frame_url: String,
    /// Loudness: append `&n=<steps>`.
    pub wave_url: String,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub audio_tracks: u32,
    pub codec: String,
    /// Moments marked while recording, in seconds.
    pub marks: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditPreview {
    /// Append `&t=<sec>`.
    pub stream_url: String,
    /// Append `&t=<sec>&h=<pixels>`.
    pub still_url: String,
    pub duration_secs: f64,
}

/// A connection that is being answered.
struct Conn {
    id: u64,
    files: Vec<PathBuf>,
    socket: TcpStream,
}

struct Still {
    plan: u64,
    size: (usize, usize),
    renderer: Renderer,
    used: Instant,
}

#[derive(Default)]
struct Shared {
    files: Mutex<HashMap<String, PathBuf>>,
    plans: Mutex<Vec<(u64, Arc<EditPlan>)>>,
    conns: Mutex<Vec<Conn>>,
    next: AtomicU64,
    /// Open videos for small pictures, and the edit whose stills are being looked at.
    small: Mutex<Vec<(PathBuf, VideoSource, Instant)>>,
    still: Mutex<Option<Still>>,
}

pub struct MediaServer {
    port: u16,
    token: String,
    shared: Arc<Shared>,
}

impl MediaServer {
    pub fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(Error::Io)?;
        let port = listener.local_addr().map_err(Error::Io)?.port();

        let mut h = DefaultHasher::new();
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().hash(&mut h);
        std::process::id().hash(&mut h);
        let token = format!("{:016x}", h.finish());

        let shared = Arc::new(Shared::default());
        let (shared_bg, tok_bg) = (shared.clone(), token.clone());
        std::thread::Builder::new()
            .name("anl-media-http".into())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let (shared, token) = (shared_bg.clone(), tok_bg.clone());
                    std::thread::Builder::new()
                        .name("anl-media-conn".into())
                        .spawn(move || {
                            let _ = handle_connection(conn, &shared, &token);
                        })
                        .ok();
                }
            })
            .map_err(Error::Io)?;
        Ok(Self { port, token, shared })
    }

    /// Register a validated recording path and return its playback descriptor.
    pub fn register(&self, path: &Path) -> PlaybackSource {
        let meta = probe_video_meta(path);
        let mut hasher = DefaultHasher::new();
        crate::plain(path).hash(&mut hasher);
        let id = format!("{:016x}", hasher.finish());
        let mut map = self.shared.files.lock().unwrap();
        if map.len() >= 256 && !map.contains_key(&id) {
            map.clear();
        }
        map.insert(id.clone(), path.to_path_buf());
        drop(map);

        let is_mp4 = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
        // Every web view plays H.264 from MP4; the rest is turned into it while it plays.
        let direct = is_mp4 && meta.codec == "H.264";
        if !is_mp4 {
            crate::media::warm_card();
        }
        let url = |what: &str| format!("http://127.0.0.1:{}/{what}/{id}?token={}", self.port, self.token);
        PlaybackSource {
            url: url(if direct { "raw" } else { "stream" }),
            live_transcode: !direct,
            raw_url: url("raw"),
            frame_url: url("frame"),
            wave_url: url("wave"),
            duration_secs: meta.duration_secs,
            width: meta.width,
            height: meta.height,
            fps: meta.fps,
            audio_tracks: meta.audio_tracks,
            codec: meta.codec,
            marks: read_marks(path),
        }
    }

    /// Makes an edit visible. Its videos must have been validated.
    pub fn preview(&self, plan: EditPlan) -> EditPreview {
        let mut plans = self.shared.plans.lock().unwrap();
        let known = plans.iter().find(|p| *p.1 == plan).map(|p| p.0);
        let duration_secs = plan.duration();
        let id = known.unwrap_or_else(|| {
            let id = self.shared.next.fetch_add(1, Ordering::Relaxed) + 1;
            if plans.len() >= 6 {
                plans.remove(0);
            }
            plans.push((id, Arc::new(plan)));
            crate::media::warm_card();
            id
        });
        let url = |what: &str| format!("http://127.0.0.1:{}/edit/{id}/{what}?token={}", self.port, self.token);
        EditPreview { stream_url: url("stream"), still_url: url("still"), duration_secs }
    }

    /// Lets go of a video that is about to be deleted: ends what is being played from it.
    pub fn release(&self, path: &Path) {
        self.shared.files.lock().unwrap().retain(|_, p| !same_file(p, path));
        self.shared.plans.lock().unwrap().retain(|p| !p.1.uses(path));
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let mut busy = false;
            for c in self.shared.conns.lock().unwrap().iter() {
                if c.files.iter().any(|f| same_file(f, path)) {
                    let _ = c.socket.shutdown(Shutdown::Both);
                    busy = true;
                }
            }
            if !busy || Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        self.shared.small.lock().unwrap().retain(|s| !same_file(&s.0, path));
        // The next still opens again what it needs.
        *self.shared.still.lock().unwrap() = None;
    }
}

/// Closes videos some time after they were last looked at.
fn tidy_later(shared: &Arc<Shared>) {
    let shared = Arc::downgrade(shared);
    let _ = std::thread::Builder::new().name("anl-media-tidy".into()).spawn(move || {
        std::thread::sleep(IDLE + Duration::from_millis(200));
        let Some(shared) = shared.upgrade() else { return };
        shared.small.lock().unwrap().retain(|s| s.2.elapsed() < IDLE);
        let mut still = shared.still.lock().unwrap();
        if still.as_ref().is_some_and(|s| s.used.elapsed() >= IDLE) {
            *still = None;
        }
    });
}

/// Takes the connection off the list when its answer is complete.
struct Listed<'a> {
    shared: &'a Shared,
    id: u64,
}

impl<'a> Listed<'a> {
    fn new(shared: &'a Shared, files: Vec<PathBuf>, socket: &TcpStream) -> std::io::Result<Self> {
        let id = shared.next.fetch_add(1, Ordering::Relaxed) + 1;
        shared.conns.lock().unwrap().push(Conn { id, files, socket: socket.try_clone()? });
        Ok(Self { shared, id })
    }
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        self.shared.conns.lock().unwrap().retain(|c| c.id != self.id);
    }
}

struct Query<'a>(&'a str);

impl Query<'_> {
    fn text(&self, key: &str) -> &str {
        self.0.split('&').filter_map(|kv| kv.split_once('=')).find(|kv| kv.0 == key).map_or("", |kv| kv.1)
    }

    fn number(&self, key: &str, or: f64) -> f64 {
        self.text(key).parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(or).max(0.0)
    }
}

fn handle_connection(mut stream: TcpStream, shared: &Arc<Shared>, expected_token: &str) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else { return Ok(()) };
    let head_only = method == "HEAD";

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

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = Query(query);
    if query.text("token") != expected_token {
        return stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
    }
    let t = query.number("t", 0.0);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts[..] {
        [what @ ("raw" | "stream" | "frame" | "wave"), id] => {
            let Some(file) = shared.files.lock().unwrap().get(id).cloned() else { return not_found(&mut stream) };
            let _listed = Listed::new(shared, vec![file.clone()], &stream)?;
            match what {
                "raw" => serve_file_range(&mut stream, &file, range_hdr.as_deref(), head_only),
                "stream" => {
                    let meta = probe_video_meta(&file);
                    let mut plan = EditPlan::whole(&file, meta.width.max(2), meta.height.max(2));
                    if meta.duration_secs > 0.0 {
                        plan.clips[0].end = meta.duration_secs;
                    }
                    live(&mut stream, &plan, t, (1920, 1080), head_only)
                }
                "frame" => match frame(shared, &file, t, query.number("h", 180.0) as usize) {
                    Ok(pic) => send(&mut stream, "image/jpeg", &pic),
                    Err(_) => not_found(&mut stream),
                },
                _ => wave(&mut stream, &file, query.number("n", 1000.0) as usize),
            }
        }
        ["edit", id, what @ ("stream" | "still")] => {
            let id = id.parse::<u64>().unwrap_or(0);
            let plan = shared.plans.lock().unwrap().iter().find(|p| p.0 == id).map(|p| p.1.clone());
            let Some(plan) = plan else { return not_found(&mut stream) };
            let _listed = Listed::new(shared, plan.files(), &stream)?;
            if what == "stream" {
                live(&mut stream, &plan, t, (1280, 1280), head_only)
            } else {
                match still(shared, id, &plan, t, query.number("h", 540.0) as usize) {
                    Ok(pic) => send(&mut stream, "image/jpeg", &pic),
                    Err(e) => {
                        log::debug!("still: {e}");
                        not_found(&mut stream)
                    }
                }
            }
        }
        _ => not_found(&mut stream),
    }
}

fn not_found(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n")
}

fn send(stream: &mut TcpStream, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: max-age=600\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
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

/// Sends an answer whose length is not known yet, piece by piece.
struct Chunked<'a>(&'a mut TcpStream);

impl Write for Chunked<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !buf.is_empty() {
            self.0.write_all(format!("{:x}\r\n", buf.len()).as_bytes())?;
            self.0.write_all(buf)?;
            self.0.write_all(b"\r\n")?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn begin_chunked(stream: &mut TcpStream, kind: &str) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes())
}

fn live(stream: &mut TcpStream, plan: &EditPlan, from: f64, most: (usize, usize), head_only: bool) -> std::io::Result<()> {
    if head_only {
        return stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        );
    }
    begin_chunked(stream, "video/mp4")?;
    match render::stream(plan, from, most, &mut Chunked(stream)) {
        Ok(()) => stream.write_all(b"0\r\n\r\n"),
        Err(e) => {
            // Mostly the player that closed the connection to jump somewhere else.
            log::debug!("live video ended: {e}");
            Ok(())
        }
    }
}

fn frame(shared: &Arc<Shared>, file: &Path, t: f64, height: usize) -> Result<Vec<u8>> {
    let mut open = shared.small.lock().unwrap();
    let mut entry = match open.iter().position(|s| s.0 == file) {
        Some(i) => open.remove(i),
        None => {
            tidy_later(shared);
            (file.to_path_buf(), VideoSource::open(file, true)?, Instant::now())
        }
    };
    let pic = small_jpeg(&mut entry.1, t, height.clamp(32, 720));
    entry.2 = Instant::now();
    if open.len() >= 6 {
        open.remove(0);
    }
    open.push(entry);
    pic
}

fn still(shared: &Arc<Shared>, id: u64, plan: &EditPlan, t: f64, height: usize) -> Result<Vec<u8>> {
    let size = render::preview_size(plan, 1920, height.clamp(64, 1080));
    let mut slot = shared.still.lock().unwrap();
    let mut s = match slot.take() {
        Some(s) if s.plan == id && s.size == size => s,
        other => {
            if other.is_none() {
                tidy_later(shared);
            }
            // The videos stay open while the edit changes under the user's hand.
            let sources = other.map(|o| o.renderer.into_sources()).unwrap_or_default();
            Still { plan: id, size, renderer: Renderer::new(plan, size.0, size.1, sources)?, used: Instant::now() }
        }
    };
    let last = (plan.duration() - 0.001).max(0.0);
    let pic = s.renderer.picture(t.min(last)).and_then(|p| unsafe { jpeg(p, 3) });
    s.used = Instant::now();
    *slot = Some(s);
    pic
}

/// One byte per step: 0 is silence, 255 full loudness.
fn wave(stream: &mut TcpStream, file: &Path, steps: usize) -> std::io::Result<()> {
    let steps = steps.clamp(16, 20_000);
    let secs = probe_video_meta(file).duration_secs;
    let Some(mut sound) = TrackReader::open(file, 0).ok().filter(|_| secs > 0.0) else {
        return not_found(stream);
    };
    begin_chunked(stream, "application/octet-stream")?;
    let step = secs * RATE as f64 / steps as f64;
    // Long videos: short looks spread over each step instead of every single sample.
    let (looks, len) = if step <= RATE as f64 * 0.5 { (1, (step.ceil() as usize).max(1)) } else { (3, RATE as usize / 25) };
    let mut bytes = Vec::with_capacity(64);
    let (mut l, mut r) = (vec![0.0f32; len], vec![0.0f32; len]);
    for i in 0..steps {
        let mut peak = 0.0f32;
        for k in 0..looks {
            let from = ((i as f64 + (k as f64 + 0.5) / looks as f64) * step - if looks == 1 { step / 2.0 } else { 0.0 }) as i64;
            l.fill(0.0);
            r.fill(0.0);
            sound.mix_into(from, 1.0, &mut l, &mut r);
            peak = l.iter().chain(&r).fold(peak, |p, v| p.max(v.abs()));
        }
        bytes.push((peak.min(1.0).sqrt() * 255.0) as u8);
        if bytes.len() == 64 || i + 1 == steps {
            Chunked(stream).write_all(&bytes)?;
            bytes.clear();
        }
    }
    stream.write_all(b"0\r\n\r\n")
}
