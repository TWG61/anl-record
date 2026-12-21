//! Shared types for AnL Record: codecs, tuned compression profiles, capture
//! modes, multi-track audio & replay settings, and persistent TOML config.

pub mod i18n;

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
    #[error("{}", i18n::tr(i18n::Text::NoEncoder))]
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
    /// Linux: AMD and Intel graphics (and others with a VA-API driver).
    Vaapi,
    Software,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::Nvenc => "NVENC",
            Backend::Amf => "AMF",
            Backend::Qsv => "QuickSync",
            Backend::Vaapi => "VA-API",
            Backend::Software => "CPU",
        }
    }
    pub fn from_vendor_id(id: u32) -> Option<Backend> {
        match id {
            0x10DE => Some(Backend::Nvenc),
            0x1002 | 0x1022 if cfg!(windows) => Some(Backend::Amf),
            0x8086 if cfg!(windows) => Some(Backend::Qsv),
            _ if cfg!(windows) => None,
            0 => None,
            // Linux: every other graphics driver (AMD, Intel, virtual ones) speaks VA-API.
            _ => Some(Backend::Vaapi),
        }
    }
}

/// Which part of the computer turns the picture into video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncoderDevice {
    /// The graphics card's encoder, unless it is missing or busy and the processor has room.
    #[default]
    Auto,
    Gpu,
    Cpu,
}

/// How busy the machine is right before a recording starts (each value 0.0..=1.0).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SystemLoad {
    pub cpu_busy: f32,
    pub logical_cores: u32,
    /// The busiest drawing engine of the graphics card that would encode, if it can be read.
    pub gpu_busy: Option<f32>,
    /// Its video encoder unit (another program may already be using it).
    pub encoder_busy: Option<f32>,
}

impl SystemLoad {
    /// Processor cores a software H.264 encoder needs for this picture size, roughly.
    pub fn cores_needed(width: u32, height: u32, fps: u32) -> f32 {
        let scale = (width as f32 * height as f32 * fps as f32) / (1920.0 * 1080.0 * 60.0);
        (2.5 * scale).max(0.5)
    }

    /// Automatic mode: true when the processor should encode instead of the graphics card.
    pub fn prefers_cpu(&self, width: u32, height: u32, fps: u32) -> bool {
        let gpu_full = self.gpu_busy.is_some_and(|b| b >= 0.90) || self.encoder_busy.is_some_and(|b| b >= 0.80);
        if !gpu_full {
            return false;
        }
        let free_cores = self.logical_cores as f32 * (1.0 - self.cpu_busy.clamp(0.0, 1.0));
        self.cpu_busy <= 0.60 && free_cores >= Self::cores_needed(width, height, fps) * 1.5
    }
}

/// Byte order of a 4-byte pixel in memory ("Bgrx" = blue, green, red, unused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelLayout {
    Bgrx,
    Rgbx,
    Bgra,
    Rgba,
}

/// A captured picture in the computer's memory (Linux capture), 4 bytes per pixel.
#[derive(Debug, Clone, Copy)]
pub struct CpuFrame<'a> {
    pub data: &'a [u8],
    /// Bytes from the start of one row to the next.
    pub stride: usize,
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
}

impl CpuFrame<'_> {
    /// True if `data` really holds `height` rows of `width` pixels.
    pub fn is_complete(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.stride >= self.width as usize * 4
            && self.data.len() >= self.stride * (self.height as usize - 1) + self.width as usize * 4
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// For weak PCs: smaller picture, fastest encoder settings.
    Light,
    #[serde(alias = "compact")]
    UltraCompact,
    Balanced,
    #[serde(alias = "hq")]
    HighQuality,
}

impl Profile {
    pub fn id(self) -> &'static str {
        match self {
            Profile::Light => "light",
            Profile::UltraCompact => "compact",
            Profile::Balanced => "balanced",
            Profile::HighQuality => "hq",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Profile::Light => "Light",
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
    /// 0 (fastest) .. 2 (best compression); mapped to a preset per backend.
    pub quality_tier: u32,
    /// Keyframe interval in seconds (kept at 2s when Instant Replay is active).
    pub gop_secs: u32,
}
impl Profile {
    /// Tallest picture this profile records; larger screens are scaled down on the GPU.
    pub fn max_height(self) -> Option<u32> {
        (self == Profile::Light).then_some(720)
    }

    /// Size to record a `width`×`height` source at (even numbers, same shape).
    pub fn output_size(self, width: u32, height: u32) -> (u32, u32) {
        let even = |v: u32| (v & !1).max(64);
        match self.max_height() {
            Some(max) if height > max => (even((width as u64 * max as u64 / height as u64) as u32), max),
            _ => (even(width), even(height)),
        }
    }

    /// Quality target and bitrate ceiling. B-frames are never used: on NVIDIA they alone
    /// raised the 3D load from under 2 % to 10-80 %.
    pub fn rate_control(self, codec: Codec, width: u32, height: u32, fps: u32) -> RateControl {
        let (mut cq, base_kbps, quality_tier, gop_secs): (u32, f64, u32, u32) = if fps > 60 {
            match self {
                Profile::Light => (30, 7_000.0, 0, 2),
                Profile::UltraCompact => (33, 3_600.0, 0, 2),
                Profile::Balanced => (29, 8_000.0, 1, 2),
                Profile::HighQuality => (25, 16_000.0, 2, 2),
            }
        } else {
            match self {
                Profile::Light => (29, 7_000.0, 0, 3),
                Profile::UltraCompact => (32, 3_600.0, 0, 4),
                Profile::Balanced => (28, 8_000.0, 1, 3),
                Profile::HighQuality => (24, 16_000.0, 2, 2),
            }
        };
        if codec == Codec::H264 {
            cq = cq.saturating_sub(4);
        }
        let scale = (width as f64 * height as f64 * fps as f64) / (1920.0 * 1080.0 * 60.0);
        let kbps = (base_kbps * scale.powf(0.75)).max(1_000.0) as u32;
        RateControl { cq, maxrate_kbps: kbps, quality_tier, gop_secs }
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
    pub encoder_device: EncoderDevice,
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
    /// `None` = not chosen in Settings: follow the installer, then Windows.
    #[serde(deserialize_with = "i18n::known")]
    pub language: Option<i18n::Lang>,
    /// The version the user does not want to be asked about again.
    pub skipped_update: Option<String>,
    /// The version that ran last, to notice that an update happened.
    pub last_version: Option<String>,
    pub audio: AudioConfig,
    pub replay: ReplayConfig,
    pub hotkeys: HotkeyConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        // Linux systems without the XDG user folders set up have no "Videos" folder on
        // record: use ~/Videos then, never a folder relative to wherever the app was started.
        let output_dir = directories::UserDirs::new()
            .and_then(|u| u.video_dir().map(|p| p.to_path_buf()).or_else(|| Some(u.home_dir().join("Videos"))))
            .map(|p| p.join("AnL Record"))
            .unwrap_or_else(|| std::env::temp_dir().join("AnL Record"));
        Self {
            output_dir,
            fps: 60,
            profile: Profile::Balanced,
            codec: None,
            encoder_device: EncoderDevice::Auto,
            capture_cursor: true,
            auto_organize_by_game: true,
            hide_from_capture: false,
            zero_overhead_mode: false,
            show_notifications: true,
            notification_sounds: true,
            hud_position: HudPosition::BottomRight,
            keep_mkv: false,
            language: None,
            skipped_update: None,
            last_version: None,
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
        let mut s = Self::load_raw(path);
        // A folder relative to wherever the app was started (an older Linux default) would
        // scatter recordings around: back to the Videos folder.
        if s.output_dir.is_relative() {
            s.output_dir = Self::default().output_dir;
        }
        s
    }

    fn load_raw(path: &Path) -> Self {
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
    #[serde(default)]
    pub encoder_device: EncoderDevice,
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
            encoder_device: EncoderDevice::Auto,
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
            encoder_device: s.encoder_device,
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

#[cfg(test)]
mod tests {
    use super::{AppSettings, Profile};
    use crate::i18n::Lang;

    #[test]
    fn unknown_language_keeps_the_other_settings() {
        let read = |s: &str| toml::from_str::<AppSettings>(s).unwrap();
        let old = read("fps = 30\nlanguage = \"zh\"");
        assert_eq!((old.language, old.fps), (None, 30));
        assert_eq!(read("language = \"fr\"").language, Some(Lang::Fr));
        assert_eq!(read("fps = 30").language, None);
    }

    #[test]
    fn encoder_device_defaults_to_auto() {
        let read = |s: &str| toml::from_str::<AppSettings>(s).unwrap();
        assert_eq!(read("fps = 30").encoder_device, super::EncoderDevice::Auto);
        assert_eq!(read("encoder_device = \"cpu\"").encoder_device, super::EncoderDevice::Cpu);
        assert_eq!(read("encoder_device = \"gpu\"").encoder_device, super::EncoderDevice::Gpu);
    }

    #[test]
    fn auto_moves_to_the_processor_only_when_it_has_room() {
        use super::SystemLoad;
        let load = |cpu: f32, cores: u32, gpu: Option<f32>, enc: Option<f32>| SystemLoad {
            cpu_busy: cpu,
            logical_cores: cores,
            gpu_busy: gpu,
            encoder_busy: enc,
        };
        // A quiet graphics card keeps the work.
        assert!(!load(0.1, 16, Some(0.3), Some(0.0)).prefers_cpu(1920, 1080, 60));
        // Unknown load keeps the work too.
        assert!(!load(0.1, 16, None, None).prefers_cpu(1920, 1080, 60));
        // A full card and an idle 12-thread processor: the processor takes it.
        assert!(load(0.2, 12, Some(0.97), Some(0.1)).prefers_cpu(1920, 1080, 60));
        // Another program uses the encoder unit.
        assert!(load(0.2, 12, Some(0.4), Some(0.9)).prefers_cpu(1920, 1080, 60));
        // A full card but a busy or small processor: stay on the card.
        assert!(!load(0.7, 12, Some(0.97), None).prefers_cpu(1920, 1080, 60));
        assert!(!load(0.1, 4, Some(0.97), None).prefers_cpu(1920, 1080, 60));
        // A 4-thread processor is enough for 720p30.
        assert!(load(0.1, 4, Some(0.97), None).prefers_cpu(1280, 720, 30));
    }

    #[test]
    fn light_profile_scales_down_only() {
        assert_eq!(Profile::Light.output_size(1920, 1080), (1280, 720));
        assert_eq!(Profile::Light.output_size(2560, 1600), (1152, 720));
        assert_eq!(Profile::Light.output_size(1280, 720), (1280, 720));
        assert_eq!(Profile::Light.output_size(801, 601), (800, 600));
        assert_eq!(Profile::Balanced.output_size(3840, 2160), (3840, 2160));
    }
}