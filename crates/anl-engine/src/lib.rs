//! Unified recording & Instant Replay engine with single-encoder packet fan-out.
//!
//! One hardware capture + encode session serves BOTH manual MKV→MP4 recording
//! (with seamless Pause/Resume timestamp rebasing) AND the thread-safe circular
//! RAM Instant Replay buffer at zero extra GPU/CPU cost.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as platform;

pub use platform::{available_encoders, displays, encoders_for_vendor, graphics_cards};
use platform::{capture_thread, timestamp_ms, timestamp_sec};

/// A screen that can be recorded, in the order the capture mode numbers them, and the
/// card that would encode it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub vendor_id: u32,
    pub gpu: String,
}

use anl_audio::{AudioSession, AudioShared};
use anl_capture::detect_foreground_game;
use anl_core::i18n::{fill, tr, Text};
use anl_core::{
    AudioStreamParams, CaptureMode, EncodedPacket, EngineState, Error, MediaClock, RecordConfig, RecordStats, Result,
    StreamKind, StreamParams,
};
use anl_encode::{EncoderChoice, VIDEO_TIME_BASE};
use anl_mux::{mux_packets_to_mp4, remux_to_mp4, MkvWriter};
use anl_replay::SharedReplayBuffer;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static CLIP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub adapter: String,
    pub encoder: EncoderChoice,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub audio_tracks: usize,
}

#[derive(Debug, Clone)]
pub struct RecordResult {
    pub session: SessionInfo,
    pub folder: String,
    pub stats: RecordStats,
    pub final_path: PathBuf,
    pub final_size_bytes: u64,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipResult {
    pub path: String,
    pub folder: String,
    pub size_mb: f64,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EngineSnapshot {
    pub state: EngineState,
    pub pipeline_running: bool,
    pub recording: bool,
    pub paused: bool,
    pub replay_armed: bool,
    pub replay_duration_secs: u32,
    pub replay_buffered_secs: f64,
    pub replay_ram_mb: f64,
    pub elapsed_secs: f64,
    pub frames_encoded: u64,
    pub frames_dropped: u64,
    pub bytes_written: u64,
    /// Moments marked in the running recording.
    pub marks: u32,
    pub encoder_label: Option<String>,
    pub adapter: Option<String>,
    pub resolution: Option<String>,
    pub fps: u32,
    /// Set when capture stopped on its own (window closed, display lost, ...).
    pub error: Option<String>,
}

#[derive(Default)]
struct SharedCounters {
    captured: AtomicU64,
    encoded: AtomicU64,
    dropped: AtomicU64,
    rec_bytes: AtomicU64,
    rec_frames: AtomicU64,
    rec_elapsed_ms: AtomicU64,
    rec_marks: AtomicU64,
    replay_bytes: AtomicU64,
    replay_buffered_ms: AtomicU64,
    recording: AtomicBool,
    paused: AtomicBool,
    replay_armed: AtomicBool,
    replay_target_secs: AtomicU64,
    error: Mutex<Option<String>>,
}

enum FanoutCmd {
    StartRecording {
        mkv_path: PathBuf,
        mp4_path: PathBuf,
        folder: String,
        keep_mkv: bool,
        reply: Sender<Result<()>>,
    },
    SetPaused {
        paused: bool,
        reply: Sender<()>,
    },
    Mark {
        reply: Sender<Option<f64>>,
    },
    StopRecording {
        reply: Sender<Result<RecordResult>>,
    },
    Shutdown,
}

/// Active single-encoder pipeline serving Recording and/or Instant Replay.
pub struct PipelineHandle {
    stop: Arc<AtomicBool>,
    pause_capture: Arc<AtomicBool>,
    force_idr: Arc<AtomicBool>,
    counters: Arc<SharedCounters>,
    replay: SharedReplayBuffer,
    cmd_tx: Sender<FanoutCmd>,
    cap_join: Option<JoinHandle<()>>,
    fan_join: Option<JoinHandle<()>>,
    vparams: StreamParams,
    aparams: Vec<AudioStreamParams>,
    pub info: SessionInfo,
    pub config: RecordConfig,
}

impl PipelineHandle {
    pub fn start(cfg: RecordConfig, audio_shared: Arc<AudioShared>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let pause_capture = Arc::new(AtomicBool::new(false));
        let force_idr = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(SharedCounters::default());
        let replay = SharedReplayBuffer::new();
        counters.replay_target_secs.store(cfg.replay_secs as u64, Ordering::Relaxed);

        let (pkt_tx, pkt_rx) = sync_channel::<EncodedPacket>(1024);
        let (cmd_tx, cmd_rx) = mpsc::channel::<FanoutCmd>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(SessionInfo, StreamParams, Vec<AudioStreamParams>)>>();

        let cfg_cap = cfg.clone();
        let stop_cap = stop.clone();
        let pause_cap = pause_capture.clone();
        let idr_cap = force_idr.clone();
        let cnt_cap = counters.clone();

        let cap_join = std::thread::Builder::new()
            .name("anl-capture".into())
            .spawn(move || {
                capture_thread(cfg_cap, audio_shared, stop_cap, pause_cap, idr_cap, cnt_cap, pkt_tx, init_tx);
            })
            .map_err(Error::Io)?;

        let (info, video_params, audio_params) = match init_rx.recv() {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                let _ = cap_join.join();
                return Err(e);
            }
            Err(_) => {
                let _ = cap_join.join();
                return Err(Error::msg("capture thread terminated during initialisation"));
            }
        };

        let info_fan = info.clone();
        let cnt_fan = counters.clone();
        let idr_fan = force_idr.clone();
        let rep_fan = replay.clone();
        let vp_fan = video_params.clone();
        let ap_fan = audio_params.clone();
        let fan_join = std::thread::Builder::new()
            .name("anl-fanout".into())
            .spawn(move || {
                fanout_thread(info_fan, vp_fan, ap_fan, cnt_fan, idr_fan, rep_fan, cmd_rx, pkt_rx);
            })
            .map_err(Error::Io)?;

        Ok(Self {
            stop,
            pause_capture,
            force_idr,
            counters,
            replay,
            cmd_tx,
            cap_join: Some(cap_join),
            fan_join: Some(fan_join),
            vparams: video_params,
            aparams: audio_params,
            info,
            config: cfg,
        })
    }

    pub fn begin_recording(&self, output_dir: &Path, auto_game: bool, keep_mkv: bool) -> Result<PathBuf> {
        let folder = resolve_folder(&self.config.mode, auto_game);
        let stamp = timestamp_sec();
        let dir = output_dir.join(&folder);
        let mkv_path = dir.join(format!("{stamp}.mkv"));
        let mp4_path = dir.join(format!("{stamp}.mp4"));

        let (rtx, rrx) = mpsc::channel();
        self.cmd_tx
            .send(FanoutCmd::StartRecording {
                mkv_path,
                mp4_path: mp4_path.clone(),
                folder,
                keep_mkv,
                reply: rtx,
            })
            .map_err(|_| Error::msg("fanout thread closed"))?;
        rrx.recv().map_err(|_| Error::msg("fanout stopped"))??;
        self.pause_capture.store(false, Ordering::SeqCst);
        self.force_idr.store(true, Ordering::SeqCst);
        Ok(mp4_path)
    }

    /// Race-free Pause / Resume: synchronizes with `fanout_thread` via priority command
    /// channel BEFORE waking or sleeping capture so the resumed IDR keyframe is NEVER missed!
    pub fn set_paused(&self, paused: bool) {
        let (rtx, rrx) = mpsc::channel();
        if self.cmd_tx.send(FanoutCmd::SetPaused { paused, reply: rtx }).is_ok() {
            let _ = rrx.recv_timeout(Duration::from_millis(500));
        }
        self.counters.paused.store(paused, Ordering::SeqCst);
        let replay_on = self.counters.replay_armed.load(Ordering::Relaxed);
        if paused {
            self.pause_capture.store(!replay_on, Ordering::SeqCst);
        } else {
            self.force_idr.store(true, Ordering::SeqCst);
            self.pause_capture.store(false, Ordering::SeqCst);
        }
        log::info!("[ENGINE] set_paused({paused}) applied (replay_armed={replay_on})");
    }

    /// Marks this moment of the running recording and returns its position in the file (seconds).
    pub fn mark(&self) -> Option<f64> {
        let (rtx, rrx) = mpsc::channel();
        self.cmd_tx.send(FanoutCmd::Mark { reply: rtx }).ok()?;
        rrx.recv_timeout(Duration::from_secs(2)).ok()?
    }

    pub fn stop_recording(&self) -> Result<RecordResult> {
        self.request_stop()?.recv().map_err(|_| Error::msg("fanout stopped"))?
    }

    /// Ask for the recording to be finished; the result arrives once the file is written.
    /// Lets callers release their lock on the pipeline while a long file is finalized.
    pub fn request_stop(&self) -> Result<Receiver<Result<RecordResult>>> {
        self.pause_capture.store(false, Ordering::SeqCst);
        let (rtx, rrx) = mpsc::channel();
        self.cmd_tx
            .send(FanoutCmd::StopRecording { reply: rtx })
            .map_err(|_| Error::msg("fanout thread closed"))?;
        Ok(rrx)
    }

    pub fn set_replay(&self, enabled: bool, duration_secs: u32) {
        if enabled {
            self.replay.arm(duration_secs, self.vparams.codec, &self.vparams.extradata);
            self.counters.replay_target_secs.store(duration_secs as u64, Ordering::Relaxed);
            self.counters.replay_armed.store(true, Ordering::SeqCst);
            self.pause_capture.store(false, Ordering::SeqCst);
            self.force_idr.store(true, Ordering::SeqCst);
        } else {
            self.counters.replay_armed.store(false, Ordering::SeqCst);
            self.replay.disarm();
            self.counters.replay_bytes.store(0, Ordering::Relaxed);
            self.counters.replay_buffered_ms.store(0, Ordering::Relaxed);
            // If currently paused without replay, let capture sleep cleanly.
            if self.counters.paused.load(Ordering::Relaxed) {
                self.pause_capture.store(true, Ordering::SeqCst);
            }
        }
        log::info!("[ENGINE] set_replay(enabled={enabled}, duration={duration_secs}s)");
    }

    /// Snapshot the circular RAM replay buffer immediately (< 0.5 ms) and mux to MP4
    /// on a dedicated background thread — NEVER freezes the encoder or drops frames,
    /// and supports rapid back-to-back clip saves with guaranteed unique filenames.
    pub fn start_save_clip(&self, output_dir: &Path, auto_game: bool) -> Result<Receiver<Result<ClipResult>>> {
        if !self.is_replay_armed() {
            return Err(Error::msg(tr(Text::ReplayOff)));
        }
        let Some((snap, param_sets)) = self.replay.snapshot() else {
            return Err(Error::msg(tr(Text::ReplayOff)));
        };
        if snap.is_empty() {
            return Err(Error::msg(tr(Text::ReplayNotReady)));
        }

        let folder = resolve_folder(&self.config.mode, auto_game);
        let seq = CLIP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dst = output_dir
            .join(&folder)
            .join(format!("Clip_{}_{:02}.mp4", timestamp_ms(), seq % 100));

        let mut vp = self.vparams.clone();
        if vp.extradata.is_empty() && !param_sets.is_empty() {
            vp.extradata = param_sets;
        }
        let ap = self.aparams.clone();
        let codec_label = self.info.encoder.codec.label().to_string();
        let (w, h) = (self.info.width, self.info.height);
        let (rtx, rrx) = mpsc::channel();

        std::thread::Builder::new()
            .name("anl-replay-dump".into())
            .spawn(move || {
                let res = mux_packets_to_mp4(&dst, &vp, &ap, &snap).map(|rep| {
                    let size_mb = std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0) as f64 / 1_048_576.0;
                    ClipResult {
                        path: dst.display().to_string(),
                        folder,
                        size_mb,
                        duration_secs: rep.duration_secs,
                        width: w,
                        height: h,
                        codec: codec_label,
                    }
                });
                let _ = rtx.send(res);
            })
            .map_err(Error::Io)?;

        Ok(rrx)
    }

    pub fn save_clip(&self, output_dir: &Path, auto_game: bool) -> Result<ClipResult> {
        let rrx = self.start_save_clip(output_dir, auto_game)?;
        rrx.recv().map_err(|_| Error::msg(tr(Text::ClipFailed)))?
    }

    pub fn is_recording(&self) -> bool {
        self.counters.recording.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.counters.paused.load(Ordering::Relaxed)
    }

    pub fn is_replay_armed(&self) -> bool {
        self.counters.replay_armed.load(Ordering::Relaxed)
    }

    pub fn state(&self) -> EngineState {
        let rec = self.is_recording();
        let paused = self.is_paused();
        let rep = self.is_replay_armed();
        if rec && paused {
            EngineState::Paused
        } else if rec {
            EngineState::Recording
        } else if rep {
            EngineState::ReplayBuffering
        } else {
            EngineState::Idle
        }
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        let i = &self.info;
        EngineSnapshot {
            state: self.state(),
            pipeline_running: true,
            recording: self.is_recording(),
            paused: self.is_paused(),
            replay_armed: self.is_replay_armed(),
            replay_duration_secs: self.counters.replay_target_secs.load(Ordering::Relaxed) as u32,
            replay_buffered_secs: self.counters.replay_buffered_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            replay_ram_mb: self.counters.replay_bytes.load(Ordering::Relaxed) as f64 / 1_048_576.0,
            elapsed_secs: self.counters.rec_elapsed_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            frames_encoded: self.counters.rec_frames.load(Ordering::Relaxed),
            frames_dropped: self.counters.dropped.load(Ordering::Relaxed),
            bytes_written: self.counters.rec_bytes.load(Ordering::Relaxed),
            marks: self.counters.rec_marks.load(Ordering::Relaxed) as u32,
            encoder_label: Some(format!("{} · {}", i.encoder.codec.label(), i.encoder.backend.label())),
            adapter: Some(i.adapter.clone()),
            resolution: Some(format!("{}×{}", i.width, i.height)),
            fps: i.fps,
            error: self.counters.error.lock().unwrap().clone(),
        }
    }

    /// Flush the encoder completely, finalize & remux the active recording, then shut down.
    pub fn stop_recording_and_shutdown(mut self) -> Result<RecordResult> {
        self.pause_capture.store(false, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.cap_join.take() {
            let _ = j.join();
        }
        let res = self.stop_recording();
        let _ = self.cmd_tx.send(FanoutCmd::Shutdown);
        if let Some(j) = self.fan_join.take() {
            let _ = j.join();
        }
        res
    }

    pub fn shutdown(mut self) {
        self.pause_capture.store(false, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.cap_join.take() {
            let _ = j.join();
        }
        let _ = self.cmd_tx.send(FanoutCmd::Shutdown);
        if let Some(j) = self.fan_join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for PipelineHandle {
    fn drop(&mut self) {
        self.pause_capture.store(false, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.cap_join.take() {
            let _ = j.join();
        }
        let _ = self.cmd_tx.send(FanoutCmd::Shutdown);
        if let Some(j) = self.fan_join.take() {
            let _ = j.join();
        }
    }
}

/// Simple standalone recorder wrapper (used by `anl-bench` CLI).
pub struct Recorder {
    handle: PipelineHandle,
    started: Instant,
    pub info: SessionInfo,
}

impl Recorder {
    pub fn start(cfg: RecordConfig) -> Result<Self> {
        let shared = AudioShared::from_config(&cfg.audio);
        let out_dir = cfg.output_dir.clone();
        let auto_game = cfg.auto_organize_by_game;
        let keep_mkv = cfg.keep_mkv;
        let replay_secs = cfg.replay_secs;
        let handle = PipelineHandle::start(cfg, shared)?;
        if replay_secs > 0 {
            handle.set_replay(true, replay_secs);
        }
        handle.begin_recording(&out_dir, auto_game, keep_mkv)?;
        let info = handle.info.clone();
        Ok(Self { handle, started: Instant::now(), info })
    }

    pub fn set_paused(&self, paused: bool) {
        self.handle.set_paused(paused);
    }

    pub fn is_paused(&self) -> bool {
        self.handle.is_paused()
    }

    pub fn save_clip(&self, output_dir: &Path) -> Result<ClipResult> {
        self.handle.save_clip(output_dir, false)
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        self.handle.snapshot()
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn stats(&self) -> RecordStats {
        let s = self.handle.snapshot();
        RecordStats {
            frames_captured: self.handle.counters.captured.load(Ordering::Relaxed),
            frames_encoded: s.frames_encoded,
            frames_dropped: s.frames_dropped,
            bytes_written: s.bytes_written,
            duration_secs: self.started.elapsed().as_secs_f64(),
            paused: s.paused,
        }
    }

    pub fn stop(self) -> Result<RecordResult> {
        self.handle.stop_recording_and_shutdown()
    }
}


// ─────────────────────────── Packet Fan-Out Thread ───────────────────────────

/// Longest stretch of sound held back while waiting for the first picture.
const MAX_PENDING_AUDIO: usize = 1024;

#[derive(Default)]
struct TrackState {
    /// Subtracted from incoming timestamps (in the stream's own units).
    offset: Option<i64>,
    last_dts: Option<i64>,
    max_pts: i64,
    last_dur: i64,
}

impl TrackState {
    /// First timestamp that does not overlap what is already in the file.
    fn end(&self) -> i64 {
        self.last_dts.map_or(0, |d| d + self.last_dur)
    }
}

struct ActiveRecording {
    writer: MkvWriter,
    mkv_path: PathBuf,
    mp4_path: PathBuf,
    folder: String,
    keep_mkv: bool,
    tracks: HashMap<StreamKind, TrackState>,
    audio_rate: i64,
    /// `None` until the keyframe that (re)starts the picture arrives. Then: how far the
    /// pipeline clock is ahead of the file's timeline, shared by every track.
    file_offset_us: Option<i64>,
    pending_audio: VecDeque<EncodedPacket>,
    paused: bool,
    last_rebased_video_dts: i64,
    frames: u64,
    bytes: u64,
    /// Marked moments, in seconds of the file (pauses are not counted).
    marks: Vec<f64>,
    write_err: Option<String>,
}

impl ActiveRecording {
    fn set_paused(&mut self, paused: bool, force_idr: &AtomicBool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        self.pending_audio.clear();
        if !paused {
            // Continue with a fresh keyframe; its position re-anchors all tracks, so the
            // paused stretch disappears from picture and sound alike.
            self.file_offset_us = None;
            force_idr.store(true, Ordering::SeqCst);
        }
    }

    /// Marks less than a second apart count as one.
    fn mark(&mut self, counters: &SharedCounters) -> f64 {
        let at = (self.last_rebased_video_dts as f64 / VIDEO_TIME_BASE as f64).max(0.1);
        match self.marks.last() {
            Some(last) if at - last < 1.0 => *last,
            _ => {
                self.marks.push(at);
                counters.rec_marks.store(self.marks.len() as u64, Ordering::Relaxed);
                at
            }
        }
    }

    fn push(&mut self, pkt: &EncodedPacket, counters: &SharedCounters) {
        if self.write_err.is_some() || self.paused {
            return;
        }
        if pkt.kind != StreamKind::Video {
            if self.file_offset_us.is_none() {
                // Sound leaves its encoder earlier than the picture it belongs to.
                if self.pending_audio.len() == MAX_PENDING_AUDIO {
                    self.pending_audio.pop_front();
                }
                self.pending_audio.push_back(pkt.clone());
            } else {
                self.write_audio(pkt, counters);
            }
            return;
        }

        if self.file_offset_us.is_none() {
            if !pkt.keyframe {
                return;
            }
            let v = self.tracks.entry(StreamKind::Video).or_default();
            let reorder = (pkt.pts - pkt.dts).max(0);
            let target_dts = match v.last_dts {
                Some(_) => v.end().max(v.max_pts + v.last_dur - reorder),
                None => 0,
            };
            let offset = pkt.dts - target_dts;
            v.offset = Some(offset);
            let shown_at_us = (pkt.pts - offset) as i128 * 1_000_000 / VIDEO_TIME_BASE as i128;
            self.file_offset_us = Some(pkt.pts_us - shown_at_us as i64);
            for (kind, t) in &mut self.tracks {
                if *kind != StreamKind::Video {
                    t.offset = None;
                }
            }
            for a in std::mem::take(&mut self.pending_audio) {
                self.write_audio(&a, counters);
            }
        }
        let offset = self.tracks.entry(StreamKind::Video).or_default().offset.unwrap_or(pkt.dts);
        self.write(pkt, pkt.dts - offset, pkt.pts - offset, counters);
        self.frames += 1;
        counters.rec_frames.store(self.frames, Ordering::Relaxed);
        self.last_rebased_video_dts = pkt.dts - offset;
        let elapsed_ms = (self.last_rebased_video_dts as i128 * 1000 / VIDEO_TIME_BASE as i128).max(0) as u64;
        counters.rec_elapsed_ms.store(elapsed_ms, Ordering::Relaxed);
    }

    fn write_audio(&mut self, pkt: &EncodedPacket, counters: &SharedCounters) {
        let Some(file_offset_us) = self.file_offset_us else { return };
        let rate = self.audio_rate;
        let t = self.tracks.entry(pkt.kind).or_default();
        let offset = *t
            .offset
            .get_or_insert_with(|| (file_offset_us as i128 * rate as i128 / 1_000_000) as i64);
        let at = pkt.dts - offset;
        let free_from = t.end();
        if at + pkt.duration / 2 < free_from {
            return; // belongs to the cut-out stretch, or is already covered
        }
        let at = at.max(free_from);
        self.write(pkt, at, at, counters);
    }

    fn write(&mut self, pkt: &EncodedPacket, dts: i64, pts: i64, counters: &SharedCounters) {
        let t = self.tracks.entry(pkt.kind).or_default();
        let dts = dts.max(t.last_dts.map_or(0, |d| d + 1));
        let pts = pts.max(dts);
        let mut out = pkt.clone();
        (out.dts, out.pts) = (dts, pts);
        if let Err(e) = self.writer.write(&out) {
            self.write_err = Some(e.to_string());
            return;
        }
        t.last_dts = Some(dts);
        t.max_pts = t.max_pts.max(pts);
        t.last_dur = pkt.duration.max(1);
        self.bytes += out.data.len() as u64;
        counters.rec_bytes.store(self.bytes, Ordering::Relaxed);
    }

    fn finish_and_remux(mut self, session: SessionInfo, counters: &SharedCounters) -> RecordResult {
        self.writer.set_marks(&self.marks, self.last_rebased_video_dts as f64 / VIDEO_TIME_BASE as f64);
        let mut warning = self.write_err;
        if let Err(e) = self.writer.finish() {
            let msg = fill(Text::MkvCloseFailed, &[&e]);
            warning = Some(warning.map_or(msg.clone(), |w| format!("{w}; {msg}")));
        }

        let mut final_path = self.mkv_path.clone();
        let mut duration_secs = (self.last_rebased_video_dts as f64) / (VIDEO_TIME_BASE as f64);
        match remux_to_mp4(&self.mkv_path, &self.mp4_path) {
            Ok(rep) if rep.packets_out > 0 => {
                final_path = self.mp4_path.clone();
                if rep.duration_secs > 0.0 {
                    duration_secs = rep.duration_secs;
                }
                if !self.keep_mkv {
                    let _ = std::fs::remove_file(&self.mkv_path);
                }
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&self.mp4_path);
                let msg = tr(Text::Mp4Empty).to_string();
                warning = Some(warning.map_or(msg.clone(), |w| format!("{w}; {msg}")));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&self.mp4_path);
                let msg = fill(Text::Mp4Failed, &[&e]);
                warning = Some(warning.map_or(msg.clone(), |w| format!("{w}; {msg}")));
            }
        }
        let final_size_bytes = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
        let stats = RecordStats {
            frames_captured: counters.captured.load(Ordering::Relaxed),
            frames_encoded: self.frames,
            frames_dropped: counters.dropped.load(Ordering::Relaxed),
            bytes_written: self.bytes,
            duration_secs,
            paused: false,
        };
        RecordResult { session, folder: self.folder, stats, final_path, final_size_bytes, warning }
    }
}

#[allow(clippy::too_many_arguments)]
fn fanout_thread(
    info: SessionInfo,
    vparams: StreamParams,
    aparams: Vec<AudioStreamParams>,
    counters: Arc<SharedCounters>,
    force_idr: Arc<AtomicBool>,
    replay: SharedReplayBuffer,
    cmd_rx: Receiver<FanoutCmd>,
    pkt_rx: Receiver<EncodedPacket>,
) {
    let mut rec: Option<ActiveRecording> = None;
    let mut running = true;

    let handle_cmd = |cmd: FanoutCmd, rec: &mut Option<ActiveRecording>, running: &mut bool| match cmd {
        FanoutCmd::StartRecording { mkv_path, mp4_path, folder, keep_mkv, reply } => {
            if rec.is_some() {
                let _ = reply.send(Err(Error::msg(tr(Text::AlreadyRecording))));
                return;
            }
            match MkvWriter::create(&mkv_path, &vparams, &aparams) {
                Ok(writer) => {
                    counters.recording.store(true, Ordering::SeqCst);
                    counters.paused.store(false, Ordering::SeqCst);
                    counters.rec_bytes.store(0, Ordering::Relaxed);
                    counters.rec_frames.store(0, Ordering::Relaxed);
                    counters.rec_elapsed_ms.store(0, Ordering::Relaxed);
                    counters.rec_marks.store(0, Ordering::Relaxed);
                    *rec = Some(ActiveRecording {
                        writer,
                        mkv_path,
                        mp4_path,
                        folder,
                        keep_mkv,
                        tracks: HashMap::new(),
                        audio_rate: aparams.first().map_or(48_000, |a| a.sample_rate as i64),
                        file_offset_us: None,
                        pending_audio: VecDeque::new(),
                        paused: false,
                        last_rebased_video_dts: 0,
                        frames: 0,
                        bytes: 0,
                        marks: Vec::new(),
                        write_err: None,
                    });
                    force_idr.store(true, Ordering::SeqCst);
                    let _ = reply.send(Ok(()));
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            }
        }
        FanoutCmd::SetPaused { paused, reply } => {
            if let Some(r) = rec.as_mut() {
                r.set_paused(paused, &force_idr);
            }
            let _ = reply.send(());
        }
        FanoutCmd::Mark { reply } => {
            let _ = reply.send(rec.as_mut().map(|r| r.mark(&counters)));
        }
        FanoutCmd::StopRecording { reply } => {
            counters.recording.store(false, Ordering::SeqCst);
            counters.paused.store(false, Ordering::SeqCst);
            match rec.take() {
                Some(active) => {
                    let info2 = info.clone();
                    let cnt2 = counters.clone();
                    if counters.replay_armed.load(Ordering::Relaxed) {
                        std::thread::spawn(move || {
                            let res = active.finish_and_remux(info2, &cnt2);
                            let _ = reply.send(Ok(res));
                        });
                    } else {
                        let res = active.finish_and_remux(info2, &cnt2);
                        let _ = reply.send(Ok(res));
                    }
                }
                None => {
                    let _ = reply.send(Err(Error::msg(tr(Text::NotRecording))));
                }
            }
        }
        FanoutCmd::Shutdown => {
            if let Some(active) = rec.take() {
                counters.recording.store(false, Ordering::SeqCst);
                let _ = active.finish_and_remux(info.clone(), &counters);
            }
            *running = false;
        }
    };

    while running {
        // Always process control commands with strict priority over packets!
        while let Ok(cmd) = cmd_rx.try_recv() {
            handle_cmd(cmd, &mut rec, &mut running);
            if !running {
                return;
            }
        }
        match pkt_rx.recv_timeout(Duration::from_millis(4)) {
            Ok(pkt) => {
                if let Some(r) = &mut rec {
                    r.push(&pkt, &counters);
                }
                if counters.replay_armed.load(Ordering::Relaxed) {
                    if let Some((bytes, secs)) = replay.push(pkt) {
                        counters.replay_bytes.store(bytes as u64, Ordering::Relaxed);
                        counters.replay_buffered_ms.store((secs * 1000.0) as u64, Ordering::Relaxed);
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // Capture/encoder flushed and closed packet channel; keep servicing commands
                // (e.g. StopRecording -> Shutdown) until Shutdown arrives or cmd_tx drops.
                while let Ok(cmd) = cmd_rx.recv() {
                    handle_cmd(cmd, &mut rec, &mut running);
                    if !running {
                        break;
                    }
                }
                break;
            }
        }
    }
}

// ─────────────────────────── Sound ───────────────────────────

/// The sound of a recording: the real devices, or a test tone for headless benchmarks.
pub(crate) fn start_audio(
    cfg: &RecordConfig,
    shared: Arc<AudioShared>,
    clock: &Arc<MediaClock>,
    stop: &Arc<AtomicBool>,
    pkt_tx: &SyncSender<EncodedPacket>,
) -> (Option<AudioSession>, Vec<AudioStreamParams>, Option<JoinHandle<()>>) {
    if cfg.synthetic && cfg.synthetic_audio {
        match anl_encode::AudioEncoder::new(StreamKind::AudioSystem, "System & Apps", cfg.audio.bitrate_kbps) {
            Ok(mut aenc) => {
                let params = vec![aenc.params.clone()];
                let stop_a = Arc::clone(stop);
                let clock_a = Arc::clone(clock);
                let pkt_tx_a = pkt_tx.clone();
                let j = std::thread::Builder::new()
                    .name("anl-synth-audio".into())
                    .spawn(move || {
                        let mut buf = [0.0f32; anl_encode::OPUS_FRAME_SAMPLES * 2];
                        let mut emitted: i64 = 0;
                        while !stop_a.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(10));
                            let Some(now) = clock_a.running_time() else { continue };
                            let target = now.as_micros() as i64 / 20_000;
                            while emitted < target {
                                let base = emitted * anl_encode::OPUS_FRAME_SAMPLES as i64;
                                for i in 0..anl_encode::OPUS_FRAME_SAMPLES {
                                    let t = (base + i as i64) as f32 / anl_encode::OPUS_SAMPLE_RATE as f32;
                                    let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.12;
                                    buf[i * 2] = s;
                                    buf[i * 2 + 1] = s;
                                }
                                let _ = aenc.encode_frame(&buf, Some(base), &mut |pkt| {
                                    let _ = pkt_tx_a.send(pkt);
                                });
                                emitted += 1;
                            }
                        }
                        let _ = aenc.flush(&mut |pkt| {
                            let _ = pkt_tx_a.send(pkt);
                        });
                    })
                    .ok();
                (None, params, j)
            }
            Err(e) => {
                log::warn!("synthetic Opus encoder failed: {e}");
                (None, Vec::new(), None)
            }
        }
    } else if !cfg.synthetic && (cfg.audio.capture_system || cfg.audio.capture_mic) {
        match AudioSession::start(&cfg.audio, shared, Arc::clone(clock), pkt_tx.clone()) {
            Ok(sess) => {
                let params = sess.streams.clone();
                (Some(sess), params, None)
            }
            Err(e) => {
                log::warn!("audio start failed ({e}); continuing video-only");
                (None, Vec::new(), None)
            }
        }
    } else {
        (None, Vec::new(), None)
    }
}

// ─────────────────────────── Helpers ───────────────────────────

fn resolve_folder(mode: &CaptureMode, auto_game: bool) -> String {
    if !auto_game {
        return "Desktop".into();
    }
    match mode {
        CaptureMode::Window { title, .. } if !title.trim().is_empty() => {
            anl_capture::clean_game_name(title)
        }
        _ => detect_foreground_game(),
    }
}

