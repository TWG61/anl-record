//! Linux sound through the PulseAudio protocol, which PipeWire also serves on newer systems:
//! computer sound from the output device's "monitor", the microphone, each app's own sound
//! stream, and the mixer's level meters.
//!
//! A connection belongs to the thread that opened it and is driven without blocking from
//! that thread's loop, the same way the Windows capture is read.

use crate::fifo::Health;
use crate::{friendly_app_label, AudioAppInfo, AudioDeviceInfo, AudioDevices};
use anl_capture::linux::{icon_data_url, process_name};
use anl_core::{Error, Result};
use libpulse_binding as pa;
use pa::callbacks::ListResult;
use pa::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pa::def::BufferAttr;
use pa::mainloop::standard::{IterateResult, Mainloop};
use pa::operation::{Operation, State as OpState};
use pa::proplist::{properties, Proplist};
use pa::sample::{Format, Spec};
use pa::stream::{FlagSet as StreamFlags, PeekResult, State as StreamState, Stream};
use pa::time::MicroSeconds;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How often the wanted device is compared with the opened one.
const DEVICE_CHECK: Duration = Duration::from_millis(1000);
const REOPEN_DELAY: Duration = Duration::from_millis(250);
const RATE: u32 = 48_000;
const FRAME_BYTES: u32 = 8;

fn wait_events(mainloop: &mut Mainloop, us: u64) {
    if mainloop.prepare(Some(MicroSeconds(us))).is_ok() {
        let _ = mainloop.poll();
        let _ = mainloop.dispatch();
    } else {
        std::thread::sleep(Duration::from_micros(us));
    }
}

/// One connection to the sound server.
struct Conn {
    // The context goes before the loop it runs on.
    context: Context,
    mainloop: Mainloop,
}

impl Conn {
    fn open() -> Option<Self> {
        let mut mainloop = Mainloop::new()?;
        let mut props = Proplist::new()?;
        let _ = props.set_str(properties::APPLICATION_NAME, "AnL Record");
        let _ = props.set_str(properties::APPLICATION_ICON_NAME, "anl-record");
        let mut context = Context::new_with_proplist(&mainloop, "AnL Record", &props)?;
        context.connect(None, ContextFlags::NOAUTOSPAWN, None).ok()?;
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            match context.get_state() {
                ContextState::Ready => return Some(Self { context, mainloop }),
                ContextState::Failed | ContextState::Terminated => return None,
                _ if Instant::now() > until => return None,
                _ => wait_events(&mut mainloop, 10_000),
            }
        }
    }

    fn good(&self) -> bool {
        self.context.get_state().is_good()
    }

    /// Takes in whatever the server sent, without waiting.
    fn pump(&mut self) {
        for _ in 0..64 {
            match self.mainloop.iterate(false) {
                IterateResult::Success(n) if n > 0 => {}
                _ => break,
            }
        }
    }

    fn wait<T: ?Sized>(&mut self, mut op: Operation<T>) -> bool {
        let until = Instant::now() + Duration::from_millis(500);
        while op.get_state() == OpState::Running {
            if Instant::now() > until || !self.good() {
                op.cancel();
                return false;
            }
            wait_events(&mut self.mainloop, 10_000);
        }
        true
    }

    /// The default output and input device names.
    fn defaults(&mut self) -> (Option<String>, Option<String>) {
        let out = Rc::new(RefCell::new((None, None)));
        let o = out.clone();
        let op = self.context.introspect().get_server_info(move |i| {
            *o.borrow_mut() = (
                i.default_sink_name.as_ref().map(|s| s.to_string()),
                i.default_source_name.as_ref().map(|s| s.to_string()),
            );
        });
        self.wait(op);
        out.take()
    }

    fn sinks(&mut self) -> Vec<Device> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let o = out.clone();
        let op = self.context.introspect().get_sink_info_list(move |r| {
            if let ListResult::Item(s) = r {
                o.borrow_mut().push(Device {
                    index: s.index,
                    name: s.name.as_deref().unwrap_or_default().to_string(),
                    description: s.description.as_deref().unwrap_or_default().to_string(),
                    monitor: s.monitor_source_name.as_ref().map(|m| m.to_string()),
                });
            }
        });
        self.wait(op);
        out.take()
    }

    /// Microphones and other inputs (the outputs' monitors left out).
    fn sources(&mut self) -> Vec<Device> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let o = out.clone();
        let op = self.context.introspect().get_source_info_list(move |r| {
            if let ListResult::Item(s) = r {
                if s.monitor_of_sink.is_none() {
                    o.borrow_mut().push(Device {
                        index: s.index,
                        name: s.name.as_deref().unwrap_or_default().to_string(),
                        description: s.description.as_deref().unwrap_or_default().to_string(),
                        monitor: None,
                    });
                }
            }
        });
        self.wait(op);
        out.take()
    }

    /// Sound streams of other apps.
    fn playing(&mut self) -> Vec<Playing> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let o = out.clone();
        let me = std::process::id();
        let op = self.context.introspect().get_sink_input_info_list(move |r| {
            if let ListResult::Item(i) = r {
                let p = &i.proplist;
                let pid = p.get_str(properties::APPLICATION_PROCESS_ID).and_then(|s| s.trim().parse().ok());
                let app_name = p.get_str(properties::APPLICATION_NAME).unwrap_or_default();
                if pid == Some(me) || app_name == "AnL Record" {
                    return;
                }
                o.borrow_mut().push(Playing {
                    index: i.index,
                    sink: i.sink,
                    pid,
                    binary: p.get_str(properties::APPLICATION_PROCESS_BINARY).unwrap_or_default(),
                    app_name,
                    icon_name: p.get_str(properties::APPLICATION_ICON_NAME).unwrap_or_default(),
                });
            }
        });
        self.wait(op);
        out.take()
    }
}

#[derive(Debug, Clone, Default)]
struct Device {
    index: u32,
    name: String,
    description: String,
    /// For an output: the name of its monitor (what it plays, as an input).
    monitor: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Playing {
    index: u32,
    sink: u32,
    pid: Option<u32>,
    binary: String,
    app_name: String,
    icon_name: String,
}

/// A recording stream; disconnected before it is let go.
struct Rec(Stream);

impl Drop for Rec {
    fn drop(&mut self) {
        let _ = self.0.disconnect();
    }
}

/// Records `device` as 48 kHz float stereo, or as level peaks (25 a second, mono).
/// `only` limits it to one app's stream on that output.
fn record(conn: &mut Conn, device: &str, only: Option<u32>, peaks: bool, let_sleep: bool) -> Option<Rec> {
    let spec = if peaks {
        Spec { format: Format::F32le, rate: 25, channels: 1 }
    } else {
        Spec { format: Format::F32le, rate: RATE, channels: 2 }
    };
    let name = if peaks { "AnL Record level" } else { "AnL Record" };
    let mut s = Stream::new(&mut conn.context, name, &spec, None)?;
    if let Some(i) = only {
        s.set_monitor_stream(i).ok()?;
    }
    // Delivered every 10 ms, at most half a second kept if the thread is held up. No
    // ADJUST_LATENCY: it would make the whole sound system wake up more often.
    let attr = BufferAttr {
        maxlength: if peaks { u32::MAX } else { RATE * FRAME_BYTES / 2 },
        tlength: u32::MAX,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: if peaks { 4 } else { RATE * FRAME_BYTES / 100 },
    };
    let mut flags = StreamFlags::NOFLAGS;
    if peaks {
        flags |= StreamFlags::PEAK_DETECT | StreamFlags::DONT_MOVE | StreamFlags::ADJUST_LATENCY;
    }
    if let_sleep {
        // Listening to an output must not keep the sound card awake when nothing plays.
        flags |= StreamFlags::DONT_INHIBIT_AUTO_SUSPEND;
    }
    s.connect_record(Some(device), Some(&attr), flags).ok()?;
    Some(Rec(s))
}

fn pa_text(e: pa::error::PAErr) -> String {
    e.to_string().unwrap_or_else(|| format!("error {}", e.0))
}

/// Appends what arrived as float samples. An error means the stream is gone.
fn read_into(s: &mut Stream, out: &mut Vec<f32>) -> std::result::Result<(), String> {
    match s.get_state() {
        StreamState::Ready => {}
        st if st.is_good() => return Ok(()),
        _ => return Err("stream closed".into()),
    }
    loop {
        match s.peek().map_err(pa_text)? {
            PeekResult::Empty => break,
            PeekResult::Hole(n) => out.resize(out.len() + n / FRAME_BYTES as usize * 2, 0.0),
            PeekResult::Data(d) => out.extend(d.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))),
        }
        s.discard().map_err(pa_text)?;
    }
    Ok(())
}

/// The preferred device if it is there, else the default (flag = fell back).
fn pick_device<'a>(list: &'a [Device], preferred: Option<&str>, default: Option<&str>) -> Option<(&'a Device, bool)> {
    if let Some(p) = preferred {
        if let Some(d) = list.iter().find(|d| d.name == p) {
            return Some((d, false));
        }
    }
    let d = default.and_then(|n| list.iter().find(|d| d.name == n)).or_else(|| list.first())?;
    Some((d, preferred.is_some()))
}

/// A capture stream that follows its device: the chosen one while it is plugged in, the
/// system default otherwise, reopened whenever either changes.
pub(crate) struct LiveCapture {
    loopback: bool,
    preferred: Option<String>,
    // The stream goes before the connection it runs on.
    stream: Option<(String, Rec)>,
    conn: Option<Conn>,
    next_check: Instant,
    health: Health,
}

impl LiveCapture {
    pub fn new(loopback: bool, preferred: Option<String>) -> Self {
        Self {
            loopback,
            preferred: preferred.filter(|p| !p.is_empty()),
            stream: None,
            conn: None,
            next_check: Instant::now(),
            health: Health::Ok,
        }
    }

    pub fn health(&self) -> Health {
        self.health
    }

    /// Release the device (the microphone-in-use indicator goes away with it).
    pub fn close(&mut self) {
        self.stream = None;
        self.conn = None;
        self.next_check = Instant::now();
    }

    /// Append queued audio to `out`, reopening the device first if needed.
    pub fn drain(&mut self, out: &mut Vec<f32>) {
        if Instant::now() >= self.next_check {
            self.next_check = Instant::now() + DEVICE_CHECK;
            self.follow_device();
        }
        let (Some(conn), Some((_, rec))) = (&mut self.conn, &mut self.stream) else { return };
        conn.pump();
        if let Err(e) = read_into(&mut rec.0, out) {
            if let Some((name, _)) = self.stream.take() {
                log::warn!("audio device lost ({name}): {e}");
            }
            self.next_check = Instant::now() + REOPEN_DELAY;
        }
    }

    fn follow_device(&mut self) {
        if !self.conn.as_ref().is_some_and(Conn::good) {
            self.stream = None;
            self.conn = Conn::open();
        }
        let Some(conn) = self.conn.as_mut() else {
            // No sound server is running.
            self.health = Health::Failed;
            return;
        };
        let (default_sink, default_source) = conn.defaults();
        let (devices, default) = if self.loopback {
            (conn.sinks(), default_sink)
        } else {
            (conn.sources(), default_source)
        };
        let Some((dev, fell_back)) = pick_device(&devices, self.preferred.as_deref(), default.as_deref()) else {
            self.stream = None;
            self.health = Health::NoDevice;
            return;
        };
        let target = if self.loopback {
            dev.monitor.clone().unwrap_or_else(|| format!("{}.monitor", dev.name))
        } else {
            dev.name.clone()
        };
        let open = matches!(&self.stream, Some((n, r)) if *n == target && r.0.get_state().is_good());
        if !open {
            self.stream = None;
            match record(conn, &target, None, false, self.loopback) {
                Some(r) => {
                    log::info!("audio device opened (loopback={}): {target}", self.loopback);
                    self.stream = Some((target, r));
                }
                None => {
                    log::warn!("audio device could not be opened: {target}");
                    self.health = Health::Failed;
                    return;
                }
            }
        }
        self.health = if fell_back { Health::Fallback } else { Health::Ok };
    }
}

/// One app's sound stream, recorded on its own.
pub(crate) struct ProcessLoopbackCapture {
    /// The sound stream's number on the server.
    pub id: u32,
    pub app_key: String,
    stream: Rec,
    conn: Conn,
}

impl ProcessLoopbackCapture {
    pub fn open(id: u32, app_key: String) -> Result<Self> {
        let mut conn = Conn::open().ok_or_else(|| Error::msg("sound server unavailable"))?;
        let input = conn
            .playing()
            .into_iter()
            .find(|p| p.index == id)
            .ok_or_else(|| Error::msg(format!("sound stream {id} ended")))?;
        let monitor = conn
            .sinks()
            .into_iter()
            .find(|s| s.index == input.sink)
            .and_then(|s| s.monitor)
            .ok_or_else(|| Error::msg(format!("output of sound stream {id} not found")))?;
        let stream = record(&mut conn, &monitor, Some(id), false, true)
            .ok_or_else(|| Error::msg(format!("sound stream {id} could not be recorded")))?;
        Ok(Self { id, app_key, stream, conn })
    }

    /// Appends what arrived (48 kHz stereo). False once the app's stream is gone.
    pub fn drain_stereo(&mut self, out: &mut Vec<f32>) -> bool {
        self.conn.pump();
        read_into(&mut self.stream.0, out).is_ok() && self.conn.good()
    }
}

/// Sound streams to record one by one: (stream number, app key).
pub(crate) fn capture_targets() -> Vec<(u32, String)> {
    let Some(mut conn) = Conn::open() else { return Vec::new() };
    conn.playing().iter().map(|p| (p.index, identity(p).0)).collect()
}

/// Names that say which library played the sound rather than which app.
fn generic_name(name: &str) -> bool {
    let l = name.trim().to_ascii_lowercase();
    [
        "webrtc", "alsa plug-in", "playstream", "audio stream", "audiostream", "pulseaudio", "pipewire",
        "sdl application", "openal", "fmod", "wine", "speech-dispatcher", "libcanberra", "playback",
    ]
    .iter()
    .any(|g| l.starts_with(g))
}

/// (key, shown name) of the app behind a sound stream. A Windows game under Wine or
/// Proton is named by its .exe, like on Windows, so per-app volumes carry over.
fn identity(p: &Playing) -> (String, String) {
    let bin = p.binary.rsplit('/').next().unwrap_or_default().to_string();
    let wine = bin.is_empty() || bin.contains("wine") || bin.contains("preloader") || bin == "proton";
    let mut stem = if wine { p.pid.and_then(process_name).unwrap_or_else(|| bin.clone()) } else { bin };
    if stem.to_ascii_lowercase().ends_with(".exe") {
        stem.truncate(stem.len() - 4);
    }
    if stem.is_empty() || (wine && stem.contains("wine")) {
        if !p.app_name.is_empty() && !generic_name(&p.app_name) {
            stem = p.app_name.trim_end_matches(".exe").to_string();
        } else if stem.is_empty() {
            stem = "app".into();
        }
    }
    let key = stem.to_ascii_lowercase();
    let label = friendly_app_label(&stem);
    // The stream's own name only when it says more than the program file ("spotify" does not).
    let name = if label.eq_ignore_ascii_case(&stem)
        && !p.app_name.is_empty()
        && !p.app_name.trim_end_matches(".exe").eq_ignore_ascii_case(&stem)
        && !generic_name(&p.app_name)
    {
        p.app_name.clone()
    } else {
        label
    };
    (key, name)
}

/// Apps playing sound now, grouped by app, with their levels.
pub fn enumerate_audio_apps(with_icons: bool) -> Vec<AudioAppInfo> {
    let (playing, peaks) = meters::snapshot();
    let mut grouped: BTreeMap<String, AudioAppInfo> = BTreeMap::new();
    for p in &playing {
        let (key, name) = identity(p);
        let peak = peaks.get(&p.index).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let entry = grouped.entry(key.clone()).or_insert_with(|| AudioAppInfo {
            icon: if with_icons { icon_data_url(&[&p.icon_name, &key, &p.binary]) } else { None },
            app_key: key,
            name,
            pids: Vec::new(),
            peak: 0.0,
        });
        entry.pids.push(p.index);
        entry.peak = entry.peak.max(peak);
    }
    let mut list: Vec<AudioAppInfo> = grouped.into_values().collect();
    list.sort_by_key(|a| a.name.to_lowercase());
    list
}

pub fn enumerate_audio_devices() -> AudioDevices {
    let Some(mut conn) = Conn::open() else { return AudioDevices::default() };
    let (default_sink, default_source) = conn.defaults();
    let shown = |list: Vec<Device>, default: Option<String>| -> Vec<AudioDeviceInfo> {
        list.into_iter()
            .map(|d| AudioDeviceInfo {
                is_default: default.as_deref() == Some(d.name.as_str()),
                name: if d.description.is_empty() { d.name.clone() } else { d.description },
                id: d.name,
            })
            .collect()
    };
    let outputs = shown(conn.sinks(), default_sink);
    let inputs = shown(conn.sources(), default_source);
    AudioDevices { outputs, inputs }
}

/// The mixer's per-app levels. A helper thread keeps a small level stream open for every
/// app while somebody asks for levels, and stops a few seconds after the last question.
mod meters {
    use super::*;

    struct State {
        playing: Vec<Playing>,
        peaks: HashMap<u32, f32>,
        scanned: Option<Instant>,
        asked: Instant,
        running: bool,
    }

    fn state() -> &'static Mutex<State> {
        static S: OnceLock<Mutex<State>> = OnceLock::new();
        S.get_or_init(|| {
            Mutex::new(State { playing: Vec::new(), peaks: HashMap::new(), scanned: None, asked: Instant::now(), running: false })
        })
    }

    const SCAN: Duration = Duration::from_millis(500);
    const IDLE_STOP: Duration = Duration::from_secs(3);

    pub(super) fn snapshot() -> (Vec<Playing>, HashMap<u32, f32>) {
        {
            let mut st = state().lock().unwrap();
            st.asked = Instant::now();
            if !st.running {
                st.running = true;
                st.scanned = None;
                if std::thread::Builder::new().name("anl-audio-levels".into()).spawn(run).is_err() {
                    st.running = false;
                }
            }
        }
        // Right after the start, wait a moment for the first list.
        let until = Instant::now() + Duration::from_millis(400);
        loop {
            {
                let st = state().lock().unwrap();
                if st.scanned.is_some() || !st.running || Instant::now() > until {
                    return (st.playing.clone(), st.peaks.clone());
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn read_peak(s: &mut Stream) -> Option<f32> {
        let mut buf = Vec::new();
        read_into(s, &mut buf).ok()?;
        Some(buf.into_iter().fold(0.0f32, f32::max))
    }

    fn run() {
        let mut conn: Option<Conn> = None;
        // Dropped before the connection.
        let mut streams: HashMap<u32, Rec> = HashMap::new();
        let mut last_scan: Option<Instant> = None;
        loop {
            {
                let mut st = state().lock().unwrap();
                if st.asked.elapsed() > IDLE_STOP {
                    st.running = false;
                    st.peaks.clear();
                    break;
                }
            }
            if !conn.as_ref().is_some_and(Conn::good) {
                streams.clear();
                conn = Conn::open();
                last_scan = None;
                if conn.is_none() {
                    let mut st = state().lock().unwrap();
                    st.playing.clear();
                    st.scanned = Some(Instant::now());
                    drop(st);
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
            let c = conn.as_mut().unwrap();
            if last_scan.is_none_or(|t| t.elapsed() >= SCAN) {
                last_scan = Some(Instant::now());
                let playing = c.playing();
                streams.retain(|idx, _| playing.iter().any(|p| p.index == *idx));
                let missing: Vec<&Playing> = playing.iter().filter(|p| !streams.contains_key(&p.index)).collect();
                if !missing.is_empty() {
                    let sinks = c.sinks();
                    for p in missing {
                        let monitor = sinks.iter().find(|s| s.index == p.sink).and_then(|s| s.monitor.clone());
                        if let Some(r) = monitor.and_then(|m| record(c, &m, Some(p.index), true, true)) {
                            streams.insert(p.index, r);
                        }
                    }
                }
                let mut st = state().lock().unwrap();
                st.playing = playing;
                st.scanned = Some(Instant::now());
            }
            c.pump();
            let mut peaks = HashMap::new();
            streams.retain(|idx, r| match read_peak(&mut r.0) {
                Some(p) => {
                    peaks.insert(*idx, p);
                    true
                }
                None => false,
            });
            state().lock().unwrap().peaks = peaks;
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(streams);
        drop(conn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str) -> Device {
        Device { name: name.into(), ..Default::default() }
    }

    #[test]
    fn chosen_device_else_default_else_first() {
        let list = [dev("hdmi"), dev("speakers"), dev("headset")];
        let name = |r: Option<(&Device, bool)>| r.map(|(d, f)| (d.name.clone(), f));
        assert_eq!(name(pick_device(&list, Some("headset"), Some("speakers"))), Some(("headset".into(), false)));
        assert_eq!(name(pick_device(&list, Some("usb"), Some("speakers"))), Some(("speakers".into(), true)));
        assert_eq!(name(pick_device(&list, None, Some("speakers"))), Some(("speakers".into(), false)));
        assert_eq!(name(pick_device(&list, None, Some("gone"))), Some(("hdmi".into(), false)));
        assert_eq!(name(pick_device(&[], None, Some("speakers"))), None);
    }

    #[test]
    fn apps_are_named_like_on_windows() {
        let play = |binary: &str, app: &str| Playing { binary: binary.into(), app_name: app.into(), ..Default::default() };
        assert_eq!(identity(&play("firefox", "Firefox")), ("firefox".into(), "Firefox".into()));
        assert_eq!(identity(&play("Discord", "WEBRTC VoiceEngine")), ("discord".into(), "Discord".into()));
        assert_eq!(identity(&play("/usr/bin/spotify", "spotify")), ("spotify".into(), "Spotify".into()));
        assert_eq!(identity(&play("cs2", "SDL Application")), ("cs2".into(), "Counter-Strike 2".into()));
        assert_eq!(identity(&play("someplayer", "Some Player")), ("someplayer".into(), "Some Player".into()));
        // A Wine game without a readable process: the name the game gave its stream.
        assert_eq!(identity(&play("wine64-preloader", "Witcher3.exe")), ("witcher3".into(), "Witcher3".into()));
        assert_eq!(identity(&play("", "")), ("app".into(), "App".into()));
    }

    #[test]
    fn library_names_are_not_app_names() {
        assert!(generic_name("WEBRTC VoiceEngine"));
        assert!(generic_name("ALSA plug-in [mpv]"));
        assert!(!generic_name("Spotify"));
    }
}
