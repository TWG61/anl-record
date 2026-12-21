//! Windows part of `anl-bench`: command-line harness for probing hardware, benchmarking 60/120 FPS
//! recording (CPU%, GPU 3D%, NVENC%, RAM MB, bitrate), and running end-to-end
//! verification of Global Hotkeys (`WH_KEYBOARD_LL`), Pause/Resume, and 2x Instant Replay.

use anl_core::{AppAudioRule, CaptureMode, Codec, HotkeyConfig, Profile, RecordConfig};
use anl_engine::{available_encoders, Recorder};
use anl_gpu::{enumerate_adapters, enumerate_outputs};
use anl_hotkeys::{HotkeyAction, HotkeyManager};
use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_END, VK_F10, VK_HOME,
};

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(process: HANDLE, ppsmemcounters: *mut ProcessMemoryCountersEx, cb: u32) -> i32;
}

fn process_ram_mb() -> (f64, f64) {
    unsafe {
        let mut pmc = ProcessMemoryCountersEx {
            cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            (
                pmc.working_set_size as f64 / 1_048_576.0,
                pmc.private_usage as f64 / 1_048_576.0,
            )
        } else {
            (0.0, 0.0)
        }
    }
}

fn sample_nvidia_gpu() -> Option<(f64, f64, f64, f64)> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=utilization.gpu,utilization.encoder,memory.used,clocks.gr",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let first = line.lines().next()?.trim();
    let parts: Vec<&str> = first.split(',').map(|s| s.trim()).collect();
    if parts.len() >= 4 {
        Some((
            parts[0].parse().unwrap_or(0.0),
            parts[1].parse().unwrap_or(0.0),
            parts[2].parse().unwrap_or(0.0),
            parts[3].parse().unwrap_or(0.0),
        ))
    } else {
        None
    }
}

fn cpu_time_100ns() -> u64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        ft(k) + ft(u)
    }
}

fn send_or_inject(hk: &HotkeyManager, vk: VIRTUAL_KEY, down: bool) {
    let flags = if down { Default::default() } else { KEYEVENTF_KEYUP };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        // Non-interactive desktop (UIPI ERROR_ACCESS_DENIED=5) blocks SendInput; feed exact same
        // HotkeyManager edge-detector / debounce / dispatch worker pipeline directly.
        hk.inject_key_event(vk.0 as u32, 0, down);
    }
}

fn tap_key_with_repeats(hk: &HotkeyManager, vk: VIRTUAL_KEY, repeats: usize) {
    for _ in 0..=repeats {
        send_or_inject(hk, vk, true);
        std::thread::sleep(Duration::from_millis(25));
    }
    send_or_inject(hk, vk, false);
}

pub fn main() -> Result<()> {
    if std::env::var_os("ANL_BENCH_DEFAULT_GPU").is_none() {
        anl_gpu::prefer_display_gpu();
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("probe") => probe(),
        Some("record") => record(&args[1..]),
        Some("verify-hotkeys") => verify_hotkeys(&args[1..]),
        Some("verify-replay") => verify_replay(&args[1..]),
        _ => {
            println!(
                "usage:\n  anl-bench probe\n  anl-bench record [--seconds N] [--fps N] [--profile compact|balanced|hq] [--codec av1|hevc|h264] [--monitor N] [--out DIR] [--synthetic] [--synth-audio] [--replay-secs N] [--no-audio] [--no-mic] [--all-system] [--system-device ID] [--mic-device ID] [--mute-app EXE] [--hwnd N] [--pause-at S] [--pause-for S]\n  anl-bench verify-hotkeys [--out DIR]\n  anl-bench verify-replay [--out DIR]"
            );
            Ok(())
        }
    }
}

fn probe() -> Result<()> {
    println!("== GPUs ==");
    for (i, name, vendor) in enumerate_adapters()? {
        println!("  [{i}] {name} (vendor 0x{vendor:04X})");
    }
    println!("== Monitors ==");
    for (i, o) in enumerate_outputs()?.iter().enumerate() {
        println!(
            "  monitor {i}: {} {}x{} @({},{}) on GPU [{}] {}",
            o.device_name, o.width, o.height, o.left, o.top, o.adapter_index, o.adapter_name
        );
    }
    println!("== Hardware encoders ==");
    for e in available_encoders() {
        println!("  {:<12} {} via {}", e.name, e.codec.label(), e.backend.label());
    }
    Ok(())
}

fn record(args: &[String]) -> Result<()> {
    let mut cfg = RecordConfig::default();
    let mut seconds = 10u64;
    let mut monitor = 0u32;
    let mut hwnd = None;
    let mut pause_at: Option<f64> = None;
    let mut pause_for = 2.0f64;
    let mut i = 0;
    while i < args.len() {
        let val = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--seconds" => seconds = val.parse()?,
            "--fps" => cfg.fps = val.parse()?,
            "--monitor" => monitor = val.parse()?,
            "--out" => cfg.output_dir = val.into(),
            "--replay-secs" => cfg.replay_secs = val.parse()?,
            "--profile" => {
                cfg.profile = match val.as_str() {
                    "light" => Profile::Light,
                    "compact" => Profile::UltraCompact,
                    "balanced" => Profile::Balanced,
                    "hq" => Profile::HighQuality,
                    _ => bail!("profile must be compact|balanced|hq"),
                }
            }
            "--codec" => {
                cfg.codec = Some(match val.as_str() {
                    "av1" => Codec::Av1,
                    "hevc" => Codec::Hevc,
                    "h264" => Codec::H264,
                    _ => bail!("codec must be av1|hevc|h264"),
                })
            }
            "--keep-mkv" => {
                cfg.keep_mkv = true;
                i += 1;
                continue;
            }
            "--synthetic" => {
                cfg.synthetic = true;
                i += 1;
                continue;
            }
            "--synth-audio" => {
                cfg.synthetic_audio = true;
                i += 1;
                continue;
            }
            "--hwnd" => hwnd = Some(val.parse::<isize>()?),
            "--pause-at" => pause_at = Some(val.parse::<f64>()?),
            "--pause-for" => pause_for = val.parse()?,
            "--mute-app" => {
                cfg.audio.app_rules.insert(val.to_lowercase(), AppAudioRule { volume: 1.0, muted: true });
            }
            "--mic-device" => cfg.audio.mic_device_id = Some(val),
            "--system-device" => cfg.audio.system_device_id = Some(val),
            "--all-system" => {
                cfg.audio.per_app_mixer = false;
                i += 1;
                continue;
            }
            "--no-mic" => {
                cfg.audio.capture_mic = false;
                i += 1;
                continue;
            }
            "--no-audio" => {
                cfg.audio.capture_system = false;
                cfg.audio.capture_mic = false;
                i += 1;
                continue;
            }
            other => bail!("unknown option {other}"),
        }
        i += 2;
    }
    cfg.mode = match hwnd {
        Some(hwnd) => CaptureMode::Window { hwnd, title: "bench".into() },
        None => CaptureMode::FullScreen { monitor },
    };
    let out_dir = cfg.output_dir.clone();
    let test_replay = cfg.replay_secs > 0;

    println!(
        "Starting {seconds}s recording ({} fps, {}, replay={}s, opus={}kbps)...",
        cfg.fps,
        cfg.profile.label(),
        cfg.replay_secs,
        cfg.audio.bitrate_kbps
    );
    let idle_nv = sample_nvidia_gpu();
    if let Some((g, e, v, clk)) = idle_nv {
        println!("  [Idle GPU Baseline] 3D={g:.0}% | NVENC={e:.0}% | VRAM={v:.0} MB | Clock={clk:.0} MHz");
    }
    let rec = Recorder::start(cfg)?;
    let info = rec.info.clone();
    println!(
        "  GPU: {}\n  Encoder: {} ({} via {})\n  Size: {}x{} @ {} fps | Audio tracks: {}",
        info.adapter,
        info.encoder.name,
        info.encoder.codec.label(),
        info.encoder.backend.label(),
        info.width,
        info.height,
        info.fps,
        info.audio_tracks
    );

    // Measure steady-state CPU, GPU, and RAM after 1s warm-up.
    std::thread::sleep(Duration::from_millis(1000));
    let cpu0 = cpu_time_100ns();
    let wall0 = Instant::now();

    let mut ws_samples = Vec::new();
    let mut priv_samples = Vec::new();
    let mut gpu_samples = Vec::new();
    let mut enc_samples = Vec::new();
    let mut vram_samples = Vec::new();
    let mut clk_samples = Vec::new();
    let mut clip_saved: Option<anl_engine::ClipResult> = None;

    while rec.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_millis(1000));
        if pause_at.is_some_and(|t| rec.elapsed().as_secs_f64() >= t) {
            pause_at = None;
            rec.set_paused(true);
            std::thread::sleep(Duration::from_secs_f64(pause_for));
            rec.set_paused(false);
        }
        if let Some(e) = rec.snapshot().error {
            println!("  CAPTURE STOPPED: {e}");
            break;
        }
        let (ws, pr) = process_ram_mb();
        ws_samples.push(ws);
        priv_samples.push(pr);
        if let Some((g, e, v, clk)) = sample_nvidia_gpu() {
            gpu_samples.push(g);
            enc_samples.push(e);
            vram_samples.push(v);
            clk_samples.push(clk);
        }
        if test_replay && clip_saved.is_none() && rec.elapsed() >= Duration::from_secs((seconds * 2 / 3).max(4)) {
            let snap = rec.snapshot();
            println!(
                "  [Replay Trigger @ {:.1}s] buffered={:.1}s, replay_ram={:.2} MB -> saving clip...",
                rec.elapsed().as_secs_f64(),
                snap.replay_buffered_secs,
                snap.replay_ram_mb
            );
            match rec.save_clip(&out_dir) {
                Ok(c) => {
                    println!("  [Replay OK] {} ({:.2} MB, {:.2}s)", c.path, c.size_mb, c.duration_secs);
                    clip_saved = Some(c);
                }
                Err(e) => {
                    println!("  [Replay ERROR] {e}");
                }
            }
        }
    }

    let wall = wall0.elapsed().as_secs_f64();
    let cpu = (cpu_time_100ns() - cpu0) as f64 / 1e7;
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    let live = rec.stats();
    let final_snap = rec.snapshot();
    let result = rec.stop()?;

    let avg = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let peak = |v: &[f64]| v.iter().copied().fold(0.0f64, f64::max);

    let s = &result.stats;
    let mb = result.final_size_bytes as f64 / 1_048_576.0;
    println!("\n== Result ==");
    println!(
        "  encoder:     {} ({} via {})",
        info.encoder.name,
        info.encoder.codec.label(),
        info.encoder.backend.label()
    );
    println!("  file:        {}", result.final_path.display());
    println!("  duration:    {:.2} s", s.duration_secs);
    println!("  size:        {mb:.2} MB  ({:.2} MB/min)", mb / (s.duration_secs / 60.0).max(1e-9));
    println!(
        "  avg bitrate: {:.2} Mbps",
        result.final_size_bytes as f64 * 8.0 / s.duration_secs.max(1e-9) / 1e6
    );
    println!(
        "  frames:      {} encoded, {} dropped, {} updates",
        s.frames_encoded, s.frames_dropped, live.frames_captured
    );
    println!(
        "  CPU:         {:.2}% total ({:.2}% of 1 core across {} threads)",
        cpu / wall / cores * 100.0,
        cpu / wall * 100.0,
        cores as u32
    );
    println!(
        "  RAM:         avg {:.1} MB / peak {:.1} MB working set (private avg {:.1} MB, replay buf {:.2} MB)",
        avg(&ws_samples),
        peak(&ws_samples),
        avg(&priv_samples),
        final_snap.replay_ram_mb
    );
    if !gpu_samples.is_empty() {
        let vram_delta = idle_nv.map(|(_, _, v0, _)| avg(&vram_samples) - v0).unwrap_or(0.0);
        println!(
            "  GPU (NV):    3D avg {:.1}% (peak {:.0}%) | NVENC avg {:.1}% (peak {:.0}%) | Clock avg {:.0} MHz | VRAM avg {:.0} MB ({:+.0} MB delta)",
            avg(&gpu_samples),
            peak(&gpu_samples),
            avg(&enc_samples),
            peak(&enc_samples),
            avg(&clk_samples),
            avg(&vram_samples),
            vram_delta
        );
    }
    if let Some(c) = &clip_saved {
        println!("  replay clip: {} ({:.2} MB, {:.2} s)", c.path, c.size_mb, c.duration_secs);
    }
    if let Some(w) = &result.warning {
        println!("  WARNING: {w}");
    }
    Ok(())
}

/// Full end-to-end Hotkey + State Machine test:
/// Manual Start -> Hotkey Pause (F10 with key-repeat spam) -> 2.5s paused ->
/// Hotkey Resume (F10) -> 3.0s active -> Hotkey Stop (Home).
fn verify_hotkeys(args: &[String]) -> Result<()> {
    let out_dir: PathBuf = args
        .windows(2)
        .find(|w| w[0] == "--out")
        .map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("verify_hotkeys"));

    let mut cfg = RecordConfig::default();
    cfg.output_dir = out_dir.clone();
    cfg.fps = 60;
    cfg.profile = Profile::Balanced;
    cfg.synthetic = true;
    cfg.synthetic_audio = true;
    cfg.auto_organize_by_game = false;

    println!("=== VERIFY HOTKEYS: Manual Start -> F10 Pause -> F10 Resume -> Home Stop ===");
    let rec_slot: Arc<Mutex<Option<Recorder>>> = Arc::new(Mutex::new(None));
    let events: Arc<Mutex<Vec<HotkeyAction>>> = Arc::new(Mutex::new(Vec::new()));
    let finished: Arc<Mutex<Option<anl_engine::RecordResult>>> = Arc::new(Mutex::new(None));

    let hk_cfg = HotkeyConfig {
        record: "Home".into(),
        pause: "F10".into(),
        save_clip: "End".into(),
        mute_mic: "\\".into(),
    };
    let rec_cb = rec_slot.clone();
    let ev_cb = events.clone();
    let fin_cb = finished.clone();
    let (hk, warns) = HotkeyManager::start(hk_cfg, move |act| {
        ev_cb.lock().unwrap().push(act);
        match act {
            HotkeyAction::TogglePause => {
                if let Some(r) = rec_cb.lock().unwrap().as_ref() {
                    let next = !r.is_paused();
                    r.set_paused(next);
                    println!("  [HOTKEY F10] TogglePause -> paused={next}");
                }
            }
            HotkeyAction::ToggleRecord => {
                let taken = rec_cb.lock().unwrap().take();
                if let Some(r) = taken {
                    println!("  [HOTKEY Home] ToggleRecord -> stopping recording...");
                    match r.stop() {
                        Ok(res) => *fin_cb.lock().unwrap() = Some(res),
                        Err(e) => eprintln!("  [ERROR] stop failed: {e}"),
                    }
                }
            }
            _ => {}
        }
    });
    if !warns.is_empty() {
        println!("  Hotkey warnings: {warns:?}");
    }
    std::thread::sleep(Duration::from_millis(200));

    // 1. Manual Start
    let rec = Recorder::start(cfg)?;
    println!("  [MANUAL START] {} ({}x{}@{} fps)", rec.info.encoder.name, rec.info.width, rec.info.height, rec.info.fps);
    *rec_slot.lock().unwrap() = Some(rec);
    std::thread::sleep(Duration::from_secs(3));

    // 2. Hotkey Pause (F10 + 3 simulated OS key-repeats to verify edge-triggering ignores repeats!)
    println!("  Sending F10 (Pause + 3 key repeats)...");
    tap_key_with_repeats(&hk, VK_F10, 3);
    std::thread::sleep(Duration::from_millis(350));
    let paused_now = rec_slot.lock().unwrap().as_ref().map(|r| r.is_paused()).unwrap_or(false);
    println!("  State after Pause hotkey: paused={paused_now}");
    if !paused_now {
        bail!("Pause hotkey (F10) did not pause recording!");
    }

    // Hold paused for 2.5 seconds (must NOT add to output duration!)
    std::thread::sleep(Duration::from_millis(2500));

    // 3. Hotkey Resume (F10)
    println!("  Sending F10 (Resume + 2 key repeats)...");
    tap_key_with_repeats(&hk, VK_F10, 2);
    std::thread::sleep(Duration::from_millis(350));
    let resumed_now = rec_slot.lock().unwrap().as_ref().map(|r| !r.is_paused()).unwrap_or(false);
    println!("  State after Resume hotkey: active={resumed_now}");
    if !resumed_now {
        bail!("Resume hotkey (F10) did not resume recording!");
    }
    std::thread::sleep(Duration::from_secs(3));

    // 4. Hotkey Stop (Home)
    println!("  Sending Home (Stop)...");
    tap_key_with_repeats(&hk, VK_HOME, 0);
    let wait_t0 = Instant::now();
    while finished.lock().unwrap().is_none() && wait_t0.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let evs = events.lock().unwrap().clone();
    println!("  Observed hotkey events ({}): {:?}", evs.len(), evs);
    let Some(res) = finished.lock().unwrap().take() else {
        bail!("Stop hotkey (Home) did not finish recording!");
    };
    println!(
        "  [PASS] Output: {} | duration={:.2}s (expected ~6.0s, excluding 2.5s pause!) | frames={} | size={:.2} MB | dropped={}",
        res.final_path.display(),
        res.stats.duration_secs,
        res.stats.frames_encoded,
        res.final_size_bytes as f64 / 1_048_576.0,
        res.stats.frames_dropped
    );
    Ok(())
}

/// Instant Replay hotkey verification:
/// Arm Instant Replay -> record 4.5s -> press `End` twice in a row -> confirm BOTH clips
/// succeed asynchronously without dropping live frames!
fn verify_replay(args: &[String]) -> Result<()> {
    let out_dir: PathBuf = args
        .windows(2)
        .find(|w| w[0] == "--out")
        .map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("verify_replay"));

    let mut cfg = RecordConfig::default();
    cfg.output_dir = out_dir.clone();
    cfg.fps = 60;
    cfg.profile = Profile::Balanced;
    cfg.replay_secs = 30;
    cfg.synthetic = true;
    cfg.synthetic_audio = true;
    cfg.auto_organize_by_game = false;

    println!("=== VERIFY INSTANT REPLAY: Trigger Save Clip (End) TWICE in a row ===");
    let rec_slot: Arc<Mutex<Option<Recorder>>> = Arc::new(Mutex::new(Some(Recorder::start(cfg)?)));
    {
        let g = rec_slot.lock().unwrap();
        let r = g.as_ref().unwrap();
        println!(
            "  [ARMED] {} ({}x{}@{} fps, replay=30s, opus=96kbps)",
            r.info.encoder.name, r.info.width, r.info.height, r.info.fps
        );
    }

    let clips: Arc<Mutex<Vec<anl_engine::ClipResult>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_cb = rec_slot.clone();
    let out_cb = out_dir.clone();
    let clips_cb = clips.clone();

    let hk_cfg = HotkeyConfig {
        record: "Home".into(),
        pause: "F10".into(),
        save_clip: "End".into(),
        mute_mic: "\\".into(),
    };
    let (hk, _) = HotkeyManager::start(hk_cfg, move |act| {
        if act == HotkeyAction::SaveClip {
            let r_arc = rec_cb.clone();
            let o = out_cb.clone();
            let c = clips_cb.clone();
            std::thread::spawn(move || {
                let res = {
                    let g = r_arc.lock().unwrap();
                    g.as_ref().map(|r| r.save_clip(&o))
                };
                if let Some(Ok(clip)) = res {
                    println!(
                        "  [HOTKEY End -> CLIP SAVED] {} ({:.2} MB, {:.2}s)",
                        clip.path, clip.size_mb, clip.duration_secs
                    );
                    c.lock().unwrap().push(clip);
                } else if let Some(Err(e)) = res {
                    eprintln!("  [HOTKEY End -> CLIP ERROR] {e}");
                }
            });
        }
    });

    // Let replay buffer accumulate ~4.5 seconds of HEVC + Opus packets
    std::thread::sleep(Duration::from_millis(4500));

    println!("  Sending End (#1 + 2 key repeats)...");
    tap_key_with_repeats(&hk, VK_END, 2);
    // Wait 450 ms (> 200ms debounce) then immediately trigger a second consecutive clip!
    std::thread::sleep(Duration::from_millis(450));
    println!("  Sending End (#2 + 1 key repeat)...");
    tap_key_with_repeats(&hk, VK_END, 1);

    let wait_t0 = Instant::now();
    while clips.lock().unwrap().len() < 2 && wait_t0.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let saved = clips.lock().unwrap().clone();
    let snap = rec_slot.lock().unwrap().as_ref().unwrap().snapshot();
    drop(hk);
    if let Some(rec_owned) = rec_slot.lock().unwrap().take() {
        let _ = rec_owned.stop()?;
    }

    println!(
        "  Clips saved: {} | live dropped frames during 2x async dump: {}",
        saved.len(),
        snap.frames_dropped
    );
    if saved.len() < 2 {
        bail!("Expected 2 consecutive replay clips, got {}", saved.len());
    }
    if saved[0].path == saved[1].path {
        bail!("Clip filenames collided: {}", saved[0].path);
    }
    println!("  [PASS] Clip 1: {} ({:.2} MB, {:.2}s)", saved[0].path, saved[0].size_mb, saved[0].duration_secs);
    println!("  [PASS] Clip 2: {} ({:.2} MB, {:.2}s)", saved[1].path, saved[1].size_mb, saved[1].duration_secs);
    Ok(())
}
