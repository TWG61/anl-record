//! Shared types for AnL Record: codecs, tuned compression profiles, capture
//! modes, multi-track audio & replay settings, and persistent TOML config.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The one clock that both the video and the audio side of a pipeline stamp packets with.
/// It only runs while capture is active, so paused time never reaches either timeline.
#[derive(Default)]
pub struct MediaClock {
    inner: Mutex<ClockState>,
}

#[derive(Default)]
struct ClockState {
    since: Option<Instant>,
    accumulated: Duration,
}

impl MediaClock {
    pub fn run(&self) {
        let mut s = self.inner.lock().unwrap();
        if s.since.is_none() {
            s.since = Some(Instant::now());
        }
    }

    pub fn hold(&self) {
        let mut s = self.inner.lock().unwrap();
        if let Some(t) = s.since.take() {
            s.accumulated += t.elapsed();
        }
    }

    /// Active time so far, or `None` while the clock is held.
    pub fn running_time(&self) -> Option<Duration> {
        let s = self.inner.lock().unwrap();
        s.since.map(|t| s.accumulated + t.elapsed())
    }

    pub fn time(&self) -> Duration {
        let s = self.inner.lock().unwrap();
        s.accumulated + s.since.map(|t| t.elapsed()).unwrap_or_default()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("Windows API error: {0}")]
    Win(String),
    #[error("FFmpeg error: {0}")]
    Ffmpeg(String),
    #[error("no usable hardware encoder found")]
    NoEncoder,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
}

/// Video codec, ordered by compression efficiency (AV1 > HEVC > H.264).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    Av1,
    Hevc,
    H264,
}

impl Codec {
    pub const PREFERENCE: [Codec; 3] = [Codec::Av1, Codec::Hevc, Codec::H264];
    pub fn label(self) -> &'static str {
        match self {
            Codec::Av1 => "AV1",
            Codec::Hevc => "HEVC",
            Codec::H264 => "H.264",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Nvenc,
    Amf,
    Qsv,
    Software,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::Nvenc => "NVENC",
            Backend::Amf => "AMF",
            Backend::Qsv => "QuickSync",
            Backend::Software => "CPU (Uyumlu)",
        }
    }
    pub fn from_vendor_id(id: u32) -> Option<Backend> {
        match id {
            0x10DE => Some(Backend::Nvenc),
            0x1002 | 0x1022 => Some(Backend::Amf),
            0x8086 => Some(Backend::Qsv),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[serde(alias = "compact")]
    UltraCompact,
    Balanced,
    #[serde(alias = "hq")]
    HighQuality,
}

impl Profile {
    pub fn id(self) -> &'static str {
        match self {
            Profile::UltraCompact => "compact",
            Profile::Balanced => "balanced",
            Profile::HighQuality => "hq",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Profile::UltraCompact => "Ultra-Compact",
            Profile::Balanced => "Balanced",
            Profile::HighQuality => "High Quality",
        }
    }
}

/// Single source of truth for the recording/replay engine state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    #[default]
    Idle,
    Recording,
    Paused,
    ReplayBuffering,
}
#[derive(Debug, Clone, Copy)]
pub struct RateControl {
    /// Constant-quality target (higher = smaller file).
    pub cq: u32,
    /// Peak bitrate ceiling in kbit/s so intense motion cannot bloat files.
    pub maxrate_kbps: u32,
    /// 0 (fastest) .. 2 (best compression); mapped to preset/multipass per backend.
    pub quality_tier: u32,
    /// Number of B-frames (used on backends that support them, e.g. NVENC).
    pub b_frames: u32,
    /// Rate-control lookahead depth in frames (NVENC).
    pub lookahead: u32,
    /// Keyframe interval in seconds (kept at 2s when Instant Replay is active).
    pub gop_secs: u32,
    /// Multipass mode: 0 = off, 1 = quarter-res, 2 = full-res.
    pub multipass: u32,
}

impl Profile {
    /// Tuned scene-adaptive parameters prioritizing tiny files AND ultra-low GPU/VRAM overhead.
    ///
    /// At <=60 FPS on NVENC HEVC (single-pass p3/p4/p5, bf=2, no CUDA lookahead/AQ):
    /// - Ultra-Compact: CQ 32, max 3 Mbps
    /// - Balanced:      CQ 28, max 6 Mbps
    /// - High Quality:  CQ 24, max 14 Mbps
    ///
    /// At >60 FPS (e.g. 120 FPS): automatically switches to low-latency zero-B-frame mode
    /// (NVENC p1/p2/p3 + tune=ll, AMF speed, bf=0) so GPU 3D load stays minimal and frame pacing stays locked.
    pub fn rate_control(self, codec: Codec, width: u32, height: u32, fps: u32) -> RateControl {
        let high_fps = fps > 60;
        let (mut cq, base_kbps, tier, bf, lookahead, gop_secs, multipass): (u32, f64, u32, u32, u32, u32, u32) =
            if high_fps {
                match self {
                    Profile::UltraCompact => (33, 3_200.0, 0, 0, 0, 2, 0),
                    Profile::Balanced => (29, 6_500.0, 1, 0, 0, 2, 0),
                    Profile::HighQuality => (25, 14_000.0, 2, 0, 0, 2, 0),
                }
            } else {
                match self {
                    Profile::UltraCompact => (32, 3_000.0, 0, 2, 0, 4, 0),
                    Profile::Balanced => (28, 6_000.0, 1, 2, 0, 3, 0),
                    Profile::HighQuality => (24, 14_000.0, 2, 2, 0, 2, 0),
                }
            };
        if codec == Codec::H264 {
            cq = cq.saturating_sub(4);
        }
        let scale = (width as f64 * height as f64 * fps as f64) / (1920.0 * 1080.0 * 60.0);
        let kbps = (base_kbps * scale.powf(0.75)).max(1_000.0) as u32;
        RateControl { cq, maxrate_kbps: kbps, quality_tier: tier, b_frames: bf, lookahead, gop_secs, multipass }
    }
}

/// Capture target: Full Screen monitor, a specific application Window, or a Custom Region.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CaptureMode {
    FullScreen { monitor: u32 },
    Window { hwnd: isize, title: String },
    Region { monitor: u32, x: i32, y: i32, width: u32, height: u32 },
}

impl Default for CaptureMode {
    fn default() -> Self {
        CaptureMode::FullScreen { monitor: 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HudPosition {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Default for HudPosition {
    fn default() -> Self {
        HudPosition::TopRight
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub record: String,
    pub pause: String,
    pub save_clip: String,
    pub mute_mic: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            record: "F9".into(),
            pause: "F10".into(),
            save_clip: "F8".into(),
            mute_mic: "Ctrl+Shift+M".into(),
        }
    }
}

/// Per-application recording-only volume & mute preference (never changes Windows speaker volume).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAudioRule {
    /// Recording gain 0.0..=1.5 (1.0 = 100%).
    pub volume: f32,
    pub muted: bool,
}

impl Default for AppAudioRule {
    fn default() -> Self {
        Self { volume: 1.0, muted: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub capture_system: bool,
    pub system_device_id: Option<String>,
    pub system_muted: bool,
    /// Recording-only master gain for System/Apps audio (0.0..=1.5).
    pub system_volume: f32,
    /// Use Windows 10 22H2+ WASAPI per-process loopback mixer so each app has independent volume/mute.
    pub per_app_mixer: bool,
    /// Per-application volume/mute overrides keyed by lowercase executable name (e.g. "discord", "spotify").
    pub app_rules: HashMap<String, AppAudioRule>,
    pub capture_mic: bool,
    pub mic_device_id: Option<String>,
    pub mic_muted: bool,
    /// Recording-only gain for Microphone (0.0..=1.5).
    pub mic_volume: f32,
    /// RNNoise lightweight neural noise suppression on mic track.
    pub mic_noise_suppression: bool,
    /// Soft-knee lookahead limiter on mic track to prevent clipping.
    pub mic_limiter: bool,
    /// true = besides the combined first track, also store system and mic as separate tracks for editing.
    pub multi_track: bool,
    /// Opus VBR bitrate per track in kbps (64..=192, default 96).
    pub bitrate_kbps: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            capture_system: true,
            system_device_id: None,
            system_muted: false,
            system_volume: 1.0,
            per_app_mixer: true,
            app_rules: HashMap::new(),
            capture_mic: true,
            mic_device_id: None,
            mic_muted: false,
            mic_volume: 1.0,
            mic_noise_suppression: true,
            mic_limiter: true,
            multi_track: true,
            bitrate_kbps: 96,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayConfig {
    /// Remember whether Instant Replay should auto-arm on startup.
    pub enabled: bool,
    /// Buffer length in seconds: 30, 60, or 300.
    pub duration_secs: u32,
}

impl Default for ReplayConfig {
    fn default() -> Self {
        Self { enabled: false, duration_secs: 60 }
    }
}

/// Persistent user configuration saved as TOML.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub output_dir: PathBuf,
    pub fps: u32,
    pub profile: Profile,
    /// `None` = Auto (AV1 > HEVC > H.264). `Some(Codec::H264)` = compatibility mode.
    pub codec: Option<Codec>,
    pub capture_cursor: bool,
    pub auto_organize_by_game: bool,
    /// Hide AnL Record window from screen capture (`WDA_EXCLUDEFROMCAPTURE`) ONLY while actively recording.
    /// Default is `false` (`WDA_NONE`) so AnL Record stays visible on Discord screen share!
    pub hide_from_capture: bool,
    /// Optional: hide/unload main window to tray when recording starts (OFF by default so UI stays accessible).
    pub zero_overhead_mode: bool,
    /// Show clean 2.5s transient event notifications (invisible to capture, no persistent overlay).
    pub show_notifications: bool,
    /// Play subtle non-intrusive chimes on start/stop/clip/mute.
    pub notification_sounds: bool,
    pub hud_position: HudPosition,
    pub keep_mkv: bool,
    pub audio: AudioConfig,
    pub replay: ReplayConfig,
    pub hotkeys: HotkeyConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        let output_dir = directories::UserDirs::new()
            .and_then(|u| u.video_dir().map(|p| p.join("AnL Record")))
            .unwrap_or_else(|| PathBuf::from("recordings"));
        Self {
            output_dir,
            fps: 60,
            profile: Profile::Balanced,
            codec: None,
            capture_cursor: true,
            auto_organize_by_game: true,
            hide_from_capture: false,
            zero_overhead_mode: false,
            show_notifications: true,
            notification_sounds: true,
            hud_position: HudPosition::BottomRight,
            keep_mkv: false,
            audio: AudioConfig::default(),
            replay: ReplayConfig::default(),
            hotkeys: HotkeyConfig::default(),
        }
    }
}

impl AppSettings {
    /// Canonical per-user settings path in `%APPDATA%\AnL Record\settings.toml`
    /// (completely outside the install directory so upgrades never touch user config).
    pub fn default_path() -> PathBuf {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("AnL Record").join("settings.toml");
        }
        directories::ProjectDirs::from("app", "AnLRecord", "AnL Record")
            .map(|d| d.config_dir().join("settings.toml"))
            .unwrap_or_else(|| PathBuf::from("settings.toml"))
    }

    fn legacy_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("app", "AnLRecord", "AnL Record")
            .map(|d| d.config_dir().join("settings.toml"))
    }

    pub fn load(path: &Path) -> Self {
        if let Ok(s) = std::fs::read_to_string(path) {
            return match toml::from_str(&s) {
                Ok(v) => v,
                Err(_) => {
                    // Keep the unreadable file instead of silently overwriting it with defaults.
                    let _ = std::fs::copy(path, path.with_extension("bozuk.toml"));
                    Self::default()
                }
            };
        }
        // Seamless one-time migration from older config location if present.
        if let Some(legacy) = Self::legacy_path() {
            if legacy != path {
                if let Ok(s) = std::fs::read_to_string(&legacy) {
                    let parsed: Self = toml::from_str(&s).unwrap_or_default();
                    let _ = parsed.save(path);
                    return parsed;
                }
            }
        }
        Self::default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| Error::msg(format!("serialize settings: {e}")))?;
        // Write next to the target and swap, so a crash mid-write cannot corrupt the settings.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// Runtime config for a recording/replay pipeline session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordConfig {
    pub output_dir: PathBuf,
    pub fps: u32,
    pub profile: Profile,
    pub codec: Option<Codec>,
    pub mode: CaptureMode,
    pub capture_cursor: bool,
    pub auto_organize_by_game: bool,
    pub keep_mkv: bool,
    pub audio: AudioConfig,
    /// When > 0, enforces 2 s GOP so replay cuts are responsive.
    pub replay_secs: u32,
    /// Synthetic test pattern for CI / headless benchmarks.
    #[serde(default)]
    pub synthetic: bool,
    /// Generate a clean synthetic stereo Opus 96 kbps audio track during synthetic benchmarks.
    #[serde(default)]
    pub synthetic_audio: bool,
}

impl Default for RecordConfig {
    fn default() -> Self {
        Self {
            output_dir: PathBuf::from("recordings"),
            fps: 60,
            profile: Profile::Balanced,
            codec: None,
            mode: CaptureMode::default(),
            capture_cursor: true,
            auto_organize_by_game: true,
            keep_mkv: false,
            audio: AudioConfig::default(),
            replay_secs: 0,
            synthetic: false,
            synthetic_audio: false,
        }
    }
}

impl RecordConfig {
    pub fn from_settings(s: &AppSettings, mode: CaptureMode, replay_secs: u32) -> Self {
        Self {
            output_dir: s.output_dir.clone(),
            fps: s.fps.clamp(15, 240),
            profile: s.profile,
            codec: s.codec,
            mode,
            capture_cursor: s.capture_cursor,
            auto_organize_by_game: s.auto_organize_by_game,
            keep_mkv: s.keep_mkv,
            audio: s.audio.clone(),
            replay_secs,
            synthetic: false,
            synthetic_audio: false,
        }
    }
}

/// Identifies which stream inside a container a packet belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamKind {
    Video,
    /// Everything the viewer should hear, as one track. Always the first audio track when present.
    AudioMix,
    AudioSystem,
    AudioMic,
}

/// One compressed video or audio packet routed through the packet fan-out.
#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub kind: StreamKind,
    pub data: Vec<u8>,
    /// Presentation / decode timestamps in the stream's own time_base.
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    /// Unified wall-clock timestamp in microseconds since pipeline start (for A/V alignment & replay).
    pub pts_us: i64,
    pub keyframe: bool,
}

/// Everything the muxer needs to describe the video stream.
#[derive(Debug, Clone)]
pub struct StreamParams {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub extradata: Vec<u8>,
    pub time_base: (i32, i32),
}

/// Everything the muxer needs to describe an Opus audio stream.
#[derive(Debug, Clone)]
pub struct AudioStreamParams {
    pub kind: StreamKind,
    pub title: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub bitrate_kbps: u32,
    pub extradata: Vec<u8>,
    pub time_base: (i32, i32),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecordStats {
    pub frames_captured: u64,
    pub frames_encoded: u64,
    pub frames_dropped: u64,
    pub bytes_written: u64,
    pub duration_secs: f64,
    pub paused: bool,
}

/// Live audio levels emitted at ~20 Hz to the UI only while visible.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioLevels {
    pub system_peak: f32,
    pub mic_peak: f32,
    pub system_muted: bool,
    pub mic_muted: bool,
    /// Per-application live peak levels keyed by lowercase exe name.
    pub app_peaks: HashMap<String, f32>,
    /// Problems the user should know about (unplugged device, blocked microphone, ...).
    pub warnings: Vec<String>,
}
