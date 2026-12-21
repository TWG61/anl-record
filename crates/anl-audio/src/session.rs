//! The recording audio thread and the idle level meters.

use crate::fifo::{Health, JitterFifo, RESERVE_FRAMES};
use crate::{block_peak, capture_targets, enumerate_audio_apps, AudioShared, ComGuard, Limiter, MicDsp};
use crate::{LiveCapture, ProcessLoopbackCapture};
use anl_core::i18n::{tr, Text};
use anl_core::{AudioConfig, AudioStreamParams, EncodedPacket, MediaClock, Result, StreamKind};
use anl_encode::{AudioEncoder, OPUS_FRAME_SAMPLES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const BLOCK: usize = OPUS_FRAME_SAMPLES * 2;
const BLOCK_US: i64 = 20_000;
const APP_SCAN: Duration = Duration::from_millis(1500);
const METER_SCAN: Duration = Duration::from_millis(500);

struct AppSlot {
    cap: ProcessLoopbackCapture,
    fifo: JitterFifo,
}

/// Computer sound: the whole output device, or each app on its own when the user
/// has given some app its own volume. The whole-device path misses nothing (system
/// sounds, apps that just started) and needs a single stream, so it is preferred.
struct SystemSource {
    allow_per_app: bool,
    per_app: bool,
    whole: LiveCapture,
    fifo: JitterFifo,
    apps: Vec<AppSlot>,
    last_scan: Option<Instant>,
    tmp: Vec<f32>,
}

impl SystemSource {
    fn new(cfg: &AudioConfig) -> Self {
        Self {
            allow_per_app: cfg.per_app_mixer,
            per_app: false,
            whole: LiveCapture::new(true, cfg.system_device_id.clone()),
            fifo: JitterFifo::new(),
            apps: Vec::new(),
            last_scan: None,
            tmp: Vec::with_capacity(BLOCK * 4),
        }
    }

    fn health(&self) -> Health {
        if self.per_app {
            Health::Ok
        } else {
            self.whole.health()
        }
    }

    fn drain(&mut self, shared: &AudioShared) {
        let want = self.allow_per_app && shared.has_app_overrides();
        if want != self.per_app {
            self.per_app = want;
            self.apps.clear();
            self.last_scan = None;
            self.fifo = JitterFifo::new();
            if want {
                self.whole.close();
            }
        }
        if self.per_app {
            if self.last_scan.is_none_or(|t| t.elapsed() >= APP_SCAN) {
                self.last_scan = Some(Instant::now());
                self.scan_apps();
            }
        }
        if self.per_app {
            let tmp = &mut self.tmp;
            self.apps.retain_mut(|a| {
                tmp.clear();
                let alive = a.cap.drain_stereo(tmp);
                a.fifo.push(tmp);
                alive
            });
        } else {
            self.tmp.clear();
            self.whole.drain(&mut self.tmp);
            self.fifo.push(&self.tmp);
        }
    }

    fn scan_apps(&mut self) {
        let targets = capture_targets();
        self.apps.retain(|a| targets.iter().any(|(id, _)| *id == a.cap.id));
        let mut tried = 0;
        for (pid, key) in targets {
            if self.apps.iter().any(|a| a.cap.id == pid) {
                continue;
            }
            tried += 1;
            match ProcessLoopbackCapture::open(pid, key.clone()) {
                Ok(cap) => {
                    log::info!("recording app audio: {key} (pid {pid})");
                    self.apps.push(AppSlot { cap, fifo: JitterFifo::new() });
                }
                Err(e) => log::warn!("app audio unavailable: {key} (pid {pid}): {e}"),
            }
        }
        if tried > 0 && self.apps.is_empty() {
            log::warn!("per-app capture is not available here, recording the whole output instead");
            self.allow_per_app = false;
            self.per_app = false;
        }
    }

    fn keep_reserve(&mut self) {
        self.fifo.keep_reserve();
        for a in &mut self.apps {
            a.fifo.keep_reserve();
        }
    }

    fn pop(&mut self, dst: &mut [f32], shared: &AudioShared) {
        if self.per_app {
            dst.fill(0.0);
            let mut one = [0.0f32; BLOCK];
            let mut peaks: HashMap<&str, f32> = HashMap::new();
            for a in &mut self.apps {
                a.fifo.pop(&mut one);
                let gain = shared.app_gain(&a.cap.app_key);
                let p = peaks.entry(&a.cap.app_key).or_insert(0.0);
                *p = p.max(block_peak(&one) * gain);
                if gain > 0.0 {
                    for (d, s) in dst.iter_mut().zip(&one) {
                        *d += s * gain;
                    }
                }
            }
            for (k, p) in peaks {
                shared.push_app_peak(k, p);
            }
        } else {
            self.fifo.pop(dst);
        }
        let master = shared.sys_gain();
        for s in dst.iter_mut() {
            *s = (*s * master).clamp(-1.0, 1.0);
        }
    }
}

struct MicSource {
    cap: LiveCapture,
    fifo: JitterFifo,
    dsp: MicDsp,
    tmp: Vec<f32>,
}

impl MicSource {
    fn new(cfg: &AudioConfig) -> Self {
        Self {
            cap: LiveCapture::new(false, cfg.mic_device_id.clone()),
            fifo: JitterFifo::new(),
            dsp: MicDsp::new(),
            tmp: Vec::with_capacity(BLOCK * 4),
        }
    }

    fn drain(&mut self) {
        self.tmp.clear();
        self.cap.drain(&mut self.tmp);
        self.fifo.push(&self.tmp);
    }

    fn pop(&mut self, dst: &mut [f32], shared: &AudioShared) {
        if self.fifo.pop(dst) {
            self.dsp.process_960_stereo(
                dst,
                shared.mic_noise_suppression.load(Ordering::Relaxed),
                shared.mic_limiter.load(Ordering::Relaxed),
                shared.mic_gain(),
            );
        }
    }
}

/// One thread that captures, mixes and encodes every audio track of a pipeline.
pub struct AudioSession {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    pub streams: Vec<AudioStreamParams>,
}

impl AudioSession {
    pub fn start(
        cfg: &AudioConfig,
        shared: Arc<AudioShared>,
        clock: Arc<MediaClock>,
        tx: SyncSender<EncodedPacket>,
    ) -> Result<Self> {
        // Track 1 always carries everything, because players only play the first track.
        let plan: &[(StreamKind, Text)] = match (cfg.capture_system, cfg.capture_mic, cfg.multi_track) {
            (true, true, true) => &[
                (StreamKind::AudioMix, Text::TrackAll),
                (StreamKind::AudioSystem, Text::TrackSystem),
                (StreamKind::AudioMic, Text::TrackMic),
            ],
            (true, true, false) => &[(StreamKind::AudioMix, Text::TrackAll)],
            (true, false, _) => &[(StreamKind::AudioSystem, Text::TrackSystem)],
            (false, true, _) => &[(StreamKind::AudioMic, Text::TrackMic)],
            (false, false, _) => &[],
        };
        let encoders = plan
            .iter()
            .map(|(kind, title)| AudioEncoder::new(*kind, tr(*title), cfg.bitrate_kbps))
            .collect::<Result<Vec<_>>>()?;
        let streams = encoders.iter().map(|e| e.params.clone()).collect();

        let stop = Arc::new(AtomicBool::new(false));
        let join = if encoders.is_empty() {
            None
        } else {
            let (cfg, stop) = (cfg.clone(), stop.clone());
            Some(
                std::thread::Builder::new()
                    .name("anl-audio".into())
                    .spawn(move || run_session(&cfg, &shared, &clock, &stop, encoders, &tx))
                    .map_err(anl_core::Error::Io)?,
            )
        };
        Ok(Self { stop, join, streams })
    }

    pub fn stop(self) {}
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run_session(
    cfg: &AudioConfig,
    shared: &AudioShared,
    clock: &MediaClock,
    stop: &AtomicBool,
    mut encoders: Vec<AudioEncoder>,
    tx: &SyncSender<EncodedPacket>,
) {
    let _com = ComGuard::init();
    raise_thread_priority();
    clear_unused_health(cfg, shared);
    let mut sys = cfg.capture_system.then(|| SystemSource::new(cfg));
    let mut mic = cfg.capture_mic.then(|| MicSource::new(cfg));
    let mut limiter = Limiter::default();
    let (mut sbuf, mut mbuf, mut mix) = ([0.0f32; BLOCK], [0.0f32; BLOCK], [0.0f32; BLOCK]);
    let mut emitted: i64 = 0;
    let mut last_meters = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(10));
        if let Some(s) = &mut sys {
            s.drain(shared);
            shared.set_system_health(s.health());
        }
        if let Some(m) = &mut mic {
            m.drain();
            shared.set_mic_health(m.cap.health());
        }

        let Some(now) = clock.running_time() else {
            // Paused, or the first picture has not arrived yet.
            if let Some(s) = &mut sys {
                s.keep_reserve();
            }
            if let Some(m) = &mut mic {
                m.fifo.keep_reserve();
            }
            AudioShared::push_peak(&shared.system_peak, &[0.0]);
            AudioShared::push_peak(&shared.mic_peak, &[0.0]);
            continue;
        };

        let target = now.as_micros() as i64 / BLOCK_US;
        while emitted < target {
            if let Some(s) = &mut sys {
                s.pop(&mut sbuf, shared);
                AudioShared::push_peak(&shared.system_peak, &sbuf);
            }
            if let Some(m) = &mut mic {
                m.pop(&mut mbuf, shared);
                AudioShared::push_peak(&shared.mic_peak, &mbuf);
            }
            // The reserve makes every block that much older than the clock says.
            let pts = emitted * OPUS_FRAME_SAMPLES as i64 - RESERVE_FRAMES as i64;
            for enc in &mut encoders {
                let pcm: &[f32] = match enc.kind {
                    StreamKind::AudioMic => &mbuf,
                    StreamKind::AudioMix => {
                        for (d, (a, b)) in mix.iter_mut().zip(sbuf.iter().zip(&mbuf)) {
                            *d = a + b;
                        }
                        limiter.process_stereo(&mut mix);
                        &mix
                    }
                    _ => &sbuf,
                };
                if let Err(e) = enc.encode_frame(pcm, Some(pts), &mut |p| {
                    let _ = tx.send(p);
                }) {
                    log::warn!("audio encode failed: {e}");
                }
            }
            emitted += 1;
        }

        let per_app = sys.as_ref().is_some_and(|s| s.per_app);
        if !per_app && last_meters.elapsed() >= METER_SCAN {
            last_meters = Instant::now();
            refresh_app_meters(shared);
        }
    }
    for enc in &mut encoders {
        let _ = enc.flush(&mut |p| {
            let _ = tx.send(p);
        });
    }
    reset_meters(shared);
}

/// A game that uses every core must not starve the sound; this thread is idle >99% of the time.
#[cfg(windows)]
fn raise_thread_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

/// Linux lets a normal user only lower a priority. Nothing is needed there: the sound server
/// runs with real-time priority and keeps half a second of sound for us.
#[cfg(not(windows))]
fn raise_thread_priority() {}

/// Per-app levels for the mixer tab, only read while somebody is looking at it.
fn refresh_app_meters(shared: &AudioShared) {
    if !shared.poll_app_meters.load(Ordering::Relaxed) || !shared.ui_visible.load(Ordering::Relaxed) {
        return;
    }
    let peaks: HashMap<String, f32> = enumerate_audio_apps(false)
        .into_iter()
        .map(|a| {
            let p = (a.peak * shared.app_gain(&a.app_key)).clamp(0.0, 1.0);
            (a.app_key, p)
        })
        .collect();
    *shared.app_peaks.lock().unwrap() = peaks;
}

fn reset_meters(shared: &AudioShared) {
    shared.system_peak.store(0, Ordering::Relaxed);
    shared.mic_peak.store(0, Ordering::Relaxed);
}

/// A source that is switched off has nothing to warn about. For the others the last known
/// state stays, so a warning does not blink away whenever the window loses focus.
fn clear_unused_health(cfg: &AudioConfig, shared: &AudioShared) {
    if !cfg.capture_system {
        shared.set_system_health(Health::Ok);
    }
    if !cfg.capture_mic {
        shared.set_mic_health(Health::Ok);
    }
}

/// Level meters for the open window while nothing is being recorded.
pub struct IdleMeterMonitor {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl IdleMeterMonitor {
    pub fn start(cfg: AudioConfig, shared: Arc<AudioShared>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let join = std::thread::Builder::new()
            .name("anl-vu-idle".into())
            .spawn(move || run_idle_meters(&cfg, &shared, &stop2))
            .ok();
        Self { stop, join }
    }

    pub fn stop(self) {}
}

impl Drop for IdleMeterMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run_idle_meters(cfg: &AudioConfig, shared: &AudioShared, stop: &AtomicBool) {
    let _com = ComGuard::init();
    clear_unused_health(cfg, shared);
    let mut sys = cfg.capture_system.then(|| LiveCapture::new(true, cfg.system_device_id.clone()));
    let mut mic = cfg.capture_mic.then(|| LiveCapture::new(false, cfg.mic_device_id.clone()));
    let mut buf = Vec::new();
    let mut hidden_ticks = 0u32;
    let mut checked = false;
    let mut last_meters = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        // Look at the devices once even if the window opened in the background.
        if checked && !shared.ui_visible.load(Ordering::Relaxed) {
            hidden_ticks += 1;
            if hidden_ticks == 8 {
                // Nobody is looking: let go of the microphone and the output device.
                for c in [&mut sys, &mut mic].into_iter().flatten() {
                    c.close();
                }
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        hidden_ticks = 0;
        checked = true;
        std::thread::sleep(Duration::from_millis(50));

        if let Some(c) = &mut sys {
            buf.clear();
            c.drain(&mut buf);
            shared.set_system_health(c.health());
            AudioShared::push_peak(&shared.system_peak, &[block_peak(&buf) * shared.sys_gain()]);
        }
        if let Some(c) = &mut mic {
            buf.clear();
            c.drain(&mut buf);
            shared.set_mic_health(c.health());
            AudioShared::push_peak(&shared.mic_peak, &[block_peak(&buf) * shared.mic_gain()]);
        }
        if last_meters.elapsed() >= METER_SCAN {
            last_meters = Instant::now();
            refresh_app_meters(shared);
        }
    }
    reset_meters(shared);
}
