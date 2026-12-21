//! System, per-application and microphone capture (Windows: WASAPI; Linux: PulseAudio,
//! which PipeWire also speaks), mic clean-up, Opus encoding and live level metering.

mod fifo;
mod session;

#[cfg(windows)]
mod capture;
#[cfg(windows)]
pub mod process_loopback;
#[cfg(windows)]
use {capture::LiveCapture, process_loopback::{capture_targets, ProcessLoopbackCapture}};
#[cfg(windows)]
pub use process_loopback::enumerate_audio_apps;

#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "linux")]
use pulse::{capture_targets, LiveCapture, ProcessLoopbackCapture};
#[cfg(target_os = "linux")]
pub use pulse::{enumerate_audio_apps, enumerate_audio_devices};

pub use session::{AudioSession, IdleMeterMonitor};

use anl_core::{AppAudioRule, AudioConfig, AudioLevels};
use anl_encode::OPUS_FRAME_SAMPLES;
use fifo::Health;
use nnnoiseless::DenoiseState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioDevices {
    pub outputs: Vec<AudioDeviceInfo>,
    pub inputs: Vec<AudioDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAppInfo {
    /// Stable lowercase key used for per-app rules (e.g. `"discord"`, `"spotify"`, `"chrome"`).
    pub app_key: String,
    /// Human-friendly label shown in the Audio Mixer UI.
    pub name: String,
    /// Windows: the processes playing sound. Linux: the sound streams of the app.
    pub pids: Vec<u32>,
    /// Live peak level 0.0..=1.0.
    pub peak: f32,
    /// Cached app icon (`data:image/...;base64,...`).
    pub icon: Option<String>,
}

/// A readable name for a program, from its file name without extension.
pub(crate) fn friendly_app_label(exe_stem: &str) -> String {
    match exe_stem.to_ascii_lowercase().as_str() {
        "chrome" | "google-chrome" | "google-chrome-stable" => "Google Chrome".into(),
        "chromium" | "chromium-browser" => "Chromium".into(),
        "msedge" | "microsoft-edge" => "Microsoft Edge".into(),
        "firefox" | "firefox-esr" | "firefox-bin" => "Firefox".into(),
        "brave" | "brave-browser" => "Brave".into(),
        "opera" | "opera_gx" => "Opera".into(),
        "discord" | "discordptb" | "discordcanary" => "Discord".into(),
        "spotify" => "Spotify".into(),
        "vlc" => "VLC Media Player".into(),
        "mpv" => "mpv".into(),
        "steamwebhelper" | "steam" => "Steam".into(),
        "valorant-win64-shipping" | "valorant" => "Valorant".into(),
        "cs2" => "Counter-Strike 2".into(),
        "league of legends" => "League of Legends".into(),
        "fortniteclient-win64-shipping" => "Fortnite".into(),
        "r5apex" => "Apex Legends".into(),
        "whatsapp" => "WhatsApp".into(),
        "telegram" | "telegram-desktop" => "Telegram".into(),
        "obs" => "OBS Studio".into(),
        _ => {
            let trimmed = exe_stem
                .trim_end_matches("-Win64-Shipping")
                .trim_end_matches("-Win32-Shipping")
                .trim_end_matches("-Linux-Shipping");
            let mut chars = trimmed.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "App".into(),
            }
        }
    }
}

#[cfg(windows)]
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
#[cfg(windows)]
use windows::Win32::Media::Audio::*;
#[cfg(windows)]
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
#[cfg(windows)]
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};

/// COM for the current thread (a no-op elsewhere).
pub(crate) struct ComGuard(#[cfg_attr(not(windows), allow(dead_code))] bool);
impl ComGuard {
    #[cfg(windows)]
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
    #[cfg(not(windows))]
    fn init() -> Self {
        Self(false)
    }
}
#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn device_id(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let p = dev.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

#[cfg(windows)]
fn device_name(dev: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
            return "Audio Device".into();
        };
        let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) else {
            return "Audio Device".into();
        };
        if let Ok(pw) = PropVariantToStringAlloc(&prop) {
            let s = pw.to_string().unwrap_or_else(|_| "Audio Device".into());
            CoTaskMemFree(Some(pw.0 as _));
            return s;
        }
        "Audio Device".into()
    }
}

#[cfg(windows)]
fn enum_flow(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<AudioDeviceInfo> {
    unsafe {
        let default_id = enumerator
            .GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|d| device_id(&d));
        let Ok(col) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = col.GetCount().unwrap_or(0);
        let mut list = Vec::with_capacity(count as usize);
        for i in 0..count {
            if let Ok(dev) = col.Item(i) {
                if let Some(id) = device_id(&dev) {
                    let is_default = default_id.as_deref() == Some(id.as_str());
                    list.push(AudioDeviceInfo { id, name: device_name(&dev), is_default });
                }
            }
        }
        list
    }
}

#[cfg(windows)]
pub fn enumerate_audio_devices() -> AudioDevices {
    let _com = ComGuard::init();
    unsafe {
        let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return AudioDevices::default();
        };
        AudioDevices {
            outputs: enum_flow(&enumerator, eRender),
            inputs: enum_flow(&enumerator, eCapture),
        }
    }
}

/// Shared live audio mixer controls & VU peaks (updated live mid-recording without restart).
pub struct AudioShared {
    pub system_peak: AtomicU32,
    pub mic_peak: AtomicU32,
    pub system_muted: AtomicBool,
    pub mic_muted: AtomicBool,
    pub system_volume: AtomicU32,
    pub mic_volume: AtomicU32,
    pub mic_noise_suppression: AtomicBool,
    pub mic_limiter: AtomicBool,
    /// True only while the main window is visible & focused (pauses idle WASAPI polling otherwise).
    pub ui_visible: AtomicBool,
    /// True only while the user is viewing the Per-App Audio Mixer tab (avoids COM session churn).
    pub poll_app_meters: AtomicBool,
    pub app_rules: Mutex<HashMap<String, AppAudioRule>>,
    pub app_peaks: Mutex<HashMap<String, f32>>,
    system_health: AtomicU8,
    mic_health: AtomicU8,
}

impl AudioShared {
    pub fn from_config(cfg: &AudioConfig) -> Arc<Self> {
        Arc::new(Self {
            system_peak: AtomicU32::new(0),
            mic_peak: AtomicU32::new(0),
            system_muted: AtomicBool::new(cfg.system_muted),
            mic_muted: AtomicBool::new(cfg.mic_muted),
            system_volume: AtomicU32::new(cfg.system_volume.clamp(0.0, 1.5).to_bits()),
            mic_volume: AtomicU32::new(cfg.mic_volume.clamp(0.0, 1.5).to_bits()),
            mic_noise_suppression: AtomicBool::new(cfg.mic_noise_suppression),
            mic_limiter: AtomicBool::new(cfg.mic_limiter),
            ui_visible: AtomicBool::new(true),
            poll_app_meters: AtomicBool::new(false),
            app_rules: Mutex::new(cfg.app_rules.clone()),
            app_peaks: Mutex::new(HashMap::new()),
            system_health: AtomicU8::new(Health::Ok as u8),
            mic_health: AtomicU8::new(Health::Ok as u8),
        })
    }

    pub fn apply_config(&self, cfg: &AudioConfig) {
        self.system_muted.store(cfg.system_muted, Ordering::Relaxed);
        self.mic_muted.store(cfg.mic_muted, Ordering::Relaxed);
        self.system_volume
            .store(cfg.system_volume.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
        self.mic_volume
            .store(cfg.mic_volume.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
        self.mic_noise_suppression
            .store(cfg.mic_noise_suppression, Ordering::Relaxed);
        self.mic_limiter.store(cfg.mic_limiter, Ordering::Relaxed);
        *self.app_rules.lock().unwrap() = cfg.app_rules.clone();
    }

    pub fn set_app_rule(&self, app_key: &str, rule: AppAudioRule) {
        self.app_rules
            .lock()
            .unwrap()
            .insert(app_key.to_ascii_lowercase(), rule);
    }

    pub fn app_gain(&self, app_key: &str) -> f32 {
        let rules = self.app_rules.lock().unwrap();
        match rules.get(app_key) {
            Some(r) if r.muted => 0.0,
            Some(r) => r.volume.clamp(0.0, 1.5),
            None => 1.0,
        }
    }

    pub fn sys_gain(&self) -> f32 {
        if self.system_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.system_volume.load(Ordering::Relaxed)).clamp(0.0, 1.5)
        }
    }

    pub fn mic_gain(&self) -> f32 {
        if self.mic_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.mic_volume.load(Ordering::Relaxed)).clamp(0.0, 1.5)
        }
    }

    pub fn levels(&self) -> AudioLevels {
        AudioLevels {
            system_peak: f32::from_bits(self.system_peak.load(Ordering::Relaxed)),
            mic_peak: f32::from_bits(self.mic_peak.load(Ordering::Relaxed)),
            system_muted: self.system_muted.load(Ordering::Relaxed),
            mic_muted: self.mic_muted.load(Ordering::Relaxed),
            app_peaks: self.app_peaks.lock().unwrap().clone(),
            warnings: [
                Health::from_code(self.system_health.load(Ordering::Relaxed)).system_text(),
                Health::from_code(self.mic_health.load(Ordering::Relaxed)).mic_text(),
            ]
            .into_iter()
            .flatten()
            .map(str::to_string)
            .collect(),
        }
    }

    fn set_system_health(&self, h: Health) {
        self.system_health.store(h as u8, Ordering::Relaxed);
    }

    fn set_mic_health(&self, h: Health) {
        self.mic_health.store(h as u8, Ordering::Relaxed);
    }

    /// True when at least one app has its own volume or is muted.
    fn has_app_overrides(&self) -> bool {
        self.app_rules
            .lock()
            .unwrap()
            .values()
            .any(|r| r.muted || (r.volume - 1.0).abs() > 0.01)
    }

    fn push_peak(slot: &AtomicU32, block: &[f32]) {
        let peak = block_peak(block);
        let prev = f32::from_bits(slot.load(Ordering::Relaxed));
        let next = if peak > prev { peak } else { prev * 0.80 + peak * 0.20 };
        slot.store(next.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    fn push_app_peak(&self, app_key: &str, peak: f32) {
        let mut map = self.app_peaks.lock().unwrap();
        let prev = map.get(app_key).copied().unwrap_or(0.0);
        let next = if peak > prev { peak } else { prev * 0.78 + peak * 0.22 };
        map.insert(app_key.to_string(), next.clamp(0.0, 1.0));
    }
}

fn block_peak(block: &[f32]) -> f32 {
    let mut p = 0.0f32;
    for &s in block {
        let a = s.abs();
        if a > p {
            p = a;
        }
    }
    p
}

/// Soft-knee fast-attack audio limiter for the microphone.
pub struct Limiter {
    gain: f32,
    threshold: f32,
    ceiling: f32,
    attack: f32,
    release: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            gain: 1.0,
            threshold: 0.84,
            ceiling: 0.977,
            attack: 1.0 - (-1.0_f32 / (0.0005 * 48000.0)).exp(),
            release: 1.0 - (-1.0_f32 / (0.060 * 48000.0)).exp(),
        }
    }
}

impl Limiter {
    pub fn process_mono(&mut self, buf: &mut [f32]) {
        for s in buf.iter_mut() {
            let a = s.abs();
            let target = if a > self.threshold {
                (self.threshold / a).min(1.0)
            } else {
                1.0
            };
            let coeff = if target < self.gain { self.attack } else { self.release };
            self.gain += (target - self.gain) * coeff;
            *s = (*s * self.gain).clamp(-self.ceiling, self.ceiling);
        }
    }

    pub fn process_stereo(&mut self, buf: &mut [f32]) {
        for f in buf.chunks_exact_mut(2) {
            let a = f[0].abs().max(f[1].abs());
            let target = if a > self.threshold { self.threshold / a } else { 1.0 };
            let coeff = if target < self.gain { self.attack } else { self.release };
            self.gain += (target - self.gain) * coeff;
            f[0] = (f[0] * self.gain).clamp(-self.ceiling, self.ceiling);
            f[1] = (f[1] * self.gain).clamp(-self.ceiling, self.ceiling);
        }
    }
}

#[cfg(windows)]
struct StereoResampler {
    ratio: f64,
    pos: f64,
    last_l: f32,
    last_r: f32,
}

#[cfg(windows)]
impl StereoResampler {
    fn new(src_rate: u32) -> Self {
        Self { ratio: src_rate as f64 / anl_encode::OPUS_SAMPLE_RATE as f64, pos: 0.0, last_l: 0.0, last_r: 0.0 }
    }

    fn push(&mut self, stereo_in: &[f32], out: &mut Vec<f32>) {
        if (self.ratio - 1.0).abs() < 1e-6 {
            out.extend_from_slice(stereo_in);
            return;
        }
        let frames = stereo_in.len() / 2;
        if frames == 0 {
            return;
        }
        while self.pos < frames as f64 {
            let i0 = self.pos.floor() as isize;
            let frac = (self.pos - i0 as f64) as f32;
            let (l0, r0) = if i0 <= 0 {
                (self.last_l, self.last_r)
            } else {
                let k = (i0 as usize - 1).min(frames - 1) * 2;
                (stereo_in[k], stereo_in[k + 1])
            };
            let k1 = (i0.max(0) as usize).min(frames - 1) * 2;
            let (l1, r1) = (stereo_in[k1], stereo_in[k1 + 1]);
            out.push(l0 + (l1 - l0) * frac);
            out.push(r0 + (r1 - r0) * frac);
            self.pos += self.ratio;
        }
        self.pos -= frames as f64;
        self.last_l = stereo_in[(frames - 1) * 2];
        self.last_r = stereo_in[(frames - 1) * 2 + 1];
    }
}

struct MicDsp {
    denoise: Box<DenoiseState<'static>>,
    limiter: Limiter,
    in_480: [f32; 480],
    out_480: [f32; 480],
    mono_960: [f32; OPUS_FRAME_SAMPLES],
}

impl MicDsp {
    fn new() -> Self {
        Self {
            denoise: DenoiseState::new(),
            limiter: Limiter::default(),
            in_480: [0.0; 480],
            out_480: [0.0; 480],
            mono_960: [0.0; OPUS_FRAME_SAMPLES],
        }
    }

    fn process_960_stereo(&mut self, stereo: &mut [f32], denoise_on: bool, limiter_on: bool, gain: f32) {
        if gain <= 0.0001 {
            stereo.fill(0.0);
            return;
        }
        for i in 0..OPUS_FRAME_SAMPLES {
            self.mono_960[i] = 0.5 * (stereo[i * 2] + stereo[i * 2 + 1]);
        }
        if denoise_on {
            for half in 0..2 {
                let off = half * 480;
                for i in 0..480 {
                    self.in_480[i] = self.mono_960[off + i] * 32768.0;
                }
                self.denoise.process_frame(&mut self.out_480, &self.in_480);
                for i in 0..480 {
                    self.mono_960[off + i] = (self.out_480[i] / 32768.0).clamp(-1.0, 1.0);
                }
            }
        }
        for s in self.mono_960.iter_mut() {
            *s *= gain;
        }
        if limiter_on {
            self.limiter.process_mono(&mut self.mono_960);
        }
        for i in 0..OPUS_FRAME_SAMPLES {
            let s = self.mono_960[i].clamp(-1.0, 1.0);
            stereo[i * 2] = s;
            stereo[i * 2 + 1] = s;
        }
    }
}
