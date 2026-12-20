#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod bootstrap;
mod lang;
mod tray;
mod update;

use anl_audio::{enumerate_audio_apps, enumerate_audio_devices, AudioAppInfo, AudioDevices, AudioShared, IdleMeterMonitor};
use anl_capture::{list_capturable_windows, pick_region, PickedRegion, WindowInfo};
use anl_core::i18n::{self, clock, decimal, fill, tr, Lang, Text};
use anl_core::{AppAudioRule, AppSettings, AudioLevels, CaptureMode, Codec, Profile, RecordConfig};
use anl_encode::{select_encoder, EncoderChoice};
use anl_engine::{available_encoders, ClipResult, EngineSnapshot, PipelineHandle};
use anl_gpu::{enumerate_adapters, enumerate_outputs};
use anl_hotkeys::{HotkeyAction, HotkeyManager};
use anl_hud::{Notifier, NotifyKind};
use anl_library::{
    export_h264_compat, optimize_svt_av1, Library, MediaServer, PlaybackSource, RecordingEntry, TranscodeResult,
};
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tray::{setup_tray, translate_tray, update_tray, TrayMood};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, IsIconic, SetForegroundWindow, SetWindowDisplayAffinity, ShowWindow, ASFW_ANY,
    SW_RESTORE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Keeps the named Win32 single-instance mutex & wakeup event alive for the primary process.
struct SingleInstanceGuard {
    mutex_raw: isize,
    wake_event_raw: isize,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if self.wake_event_raw != 0 {
                let _ = CloseHandle(HANDLE(self.wake_event_raw as *mut _));
            }
            if self.mutex_raw != 0 {
                let _ = CloseHandle(HANDLE(self.mutex_raw as *mut _));
            }
        }
    }
}

/// Enforce single instance via a Windows named mutex + auto-reset wakeup event.
/// If another instance is already running, signals it to restore & focus its window
/// and returns `None` so this secondary process can exit immediately (< 2 ms).
/// A quiet start (with Windows) leaves the running instance as it is.
fn acquire_single_instance(quiet: bool) -> Option<SingleInstanceGuard> {
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\AnLRecord_SingleInstance_Mutex")) else {
            return Some(SingleInstanceGuard { mutex_raw: 0, wake_event_raw: 0 });
        };
        let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let wake_event = CreateEventW(None, false, false, w!("Local\\AnLRecord_Wakeup_Event")).ok();

        if already_exists {
            // Allow the existing primary instance to take foreground focus cleanly, then wake it.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if let Some(ev) = wake_event {
                if !quiet {
                    let _ = SetEvent(ev);
                }
                let _ = CloseHandle(ev);
            }
            let _ = CloseHandle(mutex);
            return None;
        }

        Some(SingleInstanceGuard {
            mutex_raw: mutex.0 as isize,
            wake_event_raw: wake_event.map(|h| h.0 as isize).unwrap_or(0),
        })
    }
}

fn bring_window_to_front(win: &WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    if let Ok(hwnd_raw) = win.hwnd() {
        let hwnd = HWND(hwnd_raw.0);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    let _ = win.set_focus();
}

/// True while a full-screen game or video owns the screen, so nothing may steal its focus.
fn fullscreen_app_active() -> bool {
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|s| s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE)
}

struct AppState {
    settings: Mutex<AppSettings>,
    /// Volume sliders change settings many times a second; the ticker writes them to disk.
    settings_dirty: AtomicBool,
    settings_path: PathBuf,
    /// This is the first start after an update; the window shows what is new.
    just_updated: AtomicBool,
    /// The window was closed for the running recording and comes back when it ends.
    reopen_window: AtomicBool,
    active_mode: Mutex<CaptureMode>,
    /// Serializes all state-machine transitions (UI clicks, tray clicks, and global hotkeys)
    /// so Start/Stop/Pause/Resume/Replay can NEVER race or desync!
    action_lock: Mutex<()>,
    pipeline: Mutex<Option<PipelineHandle>>,
    audio_shared: Arc<AudioShared>,
    idle_meters: Mutex<Option<IdleMeterMonitor>>,
    hotkeys: Mutex<Option<HotkeyManager>>,
    hotkey_warnings: Mutex<Vec<String>>,
    notifier: Notifier,
    library: Library,
    media_server: MediaServer,
}

impl AppState {
    fn new() -> Self {
        let settings_path = AppSettings::default_path();
        let used_before = settings_path.exists();
        let mut settings = AppSettings::load(&settings_path);
        i18n::set_lang(lang::resolve(settings.language));

        // Versions before 0.5.3 did not write their number down.
        let version = env!("CARGO_PKG_VERSION");
        let just_updated = match &settings.last_version {
            Some(before) => update::is_newer(version, before),
            None => used_before,
        };
        if settings.last_version.as_deref() != Some(version) {
            settings.last_version = Some(version.into());
            if let Err(e) = settings.save(&settings_path) {
                log::warn!("settings could not be saved: {e}");
            }
        }
        let audio_shared = AudioShared::from_config(&settings.audio);
        let notifier = Notifier::start(settings.show_notifications, settings.notification_sounds);
        let library = Library::open_default().expect("open SQLite library");
        let media_server = MediaServer::start().expect("start local media server");
        Self {
            settings: Mutex::new(settings),
            settings_dirty: AtomicBool::new(false),
            settings_path,
            just_updated: AtomicBool::new(just_updated),
            reopen_window: AtomicBool::new(false),
            active_mode: Mutex::new(CaptureMode::default()),
            action_lock: Mutex::new(()),
            pipeline: Mutex::new(None),
            audio_shared,
            idle_meters: Mutex::new(None),
            hotkeys: Mutex::new(None),
            hotkey_warnings: Mutex::new(Vec::new()),
            notifier,
            library,
            media_server,
        }
    }

    fn flush_settings(&self) {
        if self.settings_dirty.swap(false, Ordering::Relaxed) {
            let s = self.settings.lock().unwrap().clone();
            if let Err(e) = s.save(&self.settings_path) {
                log::warn!("settings could not be saved: {e}");
            }
        }
    }

    fn ensure_idle_meters(&self, app: &AppHandle) {
        let has_pipeline = self.pipeline.lock().unwrap().is_some();
        let has_window = app.get_webview_window("main").is_some();
        let mut slot = self.idle_meters.lock().unwrap();
        if !has_pipeline && has_window {
            if slot.is_none() {
                let cfg = self.settings.lock().unwrap().audio.clone();
                *slot = Some(IdleMeterMonitor::start(cfg, self.audio_shared.clone()));
            }
        } else if let Some(mon) = slot.take() {
            mon.stop();
        }
    }

    fn snapshot(&self) -> EngineSnapshot {
        let guard = self.pipeline.lock().unwrap();
        if let Some(p) = guard.as_ref() {
            p.snapshot()
        } else {
            let s = self.settings.lock().unwrap();
            EngineSnapshot {
                replay_duration_secs: s.replay.duration_secs,
                fps: s.fps,
                ..EngineSnapshot::default()
            }
        }
    }
}

/// Control whether the AnL Record window is visible (`WDA_NONE`, default — visible on Discord
/// screen share!) or hidden from screen capture (`WDA_EXCLUDEFROMCAPTURE`, only when user opts in
/// AND an active recording is running).
fn apply_window_capture_visibility(win: &WebviewWindow, hide_from_capture: bool) {
    if let Ok(hwnd_raw) = win.hwnd() {
        let hwnd = HWND(hwnd_raw.0);
        let affinity = if hide_from_capture { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe {
            if let Err(e) = SetWindowDisplayAffinity(hwnd, affinity) {
                log::warn!("SetWindowDisplayAffinity({affinity:?}) failed: {e}");
            }
        }
    }
}

fn sync_window_capture_visibility(app: &AppHandle) {
    let state = app.state::<AppState>();
    let hide_opt = state.settings.lock().unwrap().hide_from_capture;
    let is_rec = state.snapshot().recording;
    if let Some(w) = app.get_webview_window("main") {
        apply_window_capture_visibility(&w, hide_opt && is_rec);
    }
}

fn label(c: EncoderChoice) -> String {
    format!("{} · {}", c.codec.label(), c.backend.label())
}

fn show_or_create_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        sync_window_capture_visibility(app);
        bring_window_to_front(&w);
        return;
    }
    if let Some(cfg) = app.config().app.windows.first() {
        if let Ok(w) = WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
            sync_window_capture_visibility(app);
            bring_window_to_front(&w);
        }
    }
    let state = app.state::<AppState>();
    state.ensure_idle_meters(app);
}

fn sync_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snap = state.snapshot();
    let (mood, tip) = if snap.recording && snap.paused {
        (TrayMood::Paused, Text::TrayPaused)
    } else if snap.recording {
        (TrayMood::Recording, Text::TrayRecording)
    } else if snap.replay_armed {
        (TrayMood::Replay, Text::TrayReplay)
    } else {
        (TrayMood::Idle, Text::TrayReady)
    };
    update_tray(app, mood, tr(tip));

    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("engine-status", &snap);
    }
}

// ─────────────────────────── Core Engine Actions ───────────────────────────

fn do_start_recording(app: &AppHandle, mode_opt: Option<CaptureMode>) -> Result<EngineSnapshot, String> {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();
    let res = start_recording_locked(app, &state, mode_opt);
    if res.is_err() {
        state.ensure_idle_meters(app);
    }
    res
}

fn start_recording_locked(
    app: &AppHandle,
    state: &AppState,
    mode_opt: Option<CaptureMode>,
) -> Result<EngineSnapshot, String> {
    if let Some(m) = mode_opt {
        *state.active_mode.lock().unwrap() = m;
    }
    let settings = state.settings.lock().unwrap().clone();
    let mode = state.active_mode.lock().unwrap().clone();
    state.audio_shared.apply_config(&settings.audio);

    if let Some(m) = state.idle_meters.lock().unwrap().take() {
        m.stop();
    }

    let begin = |p: &PipelineHandle| {
        p.begin_recording(&settings.output_dir, settings.auto_organize_by_game, settings.keep_mkv)
            .map(|_| p.snapshot())
            .map_err(|e| e.to_string())
    };
    let running = state.pipeline.lock().unwrap().as_ref().map(|p| {
        if p.is_recording() {
            Err(tr(Text::AlreadyRecording).to_string())
        } else {
            begin(p)
        }
    });
    let snap = match running {
        Some(r) => r?,
        None => {
            // Opening the encoder takes a moment; keep the status lock free meanwhile.
            let cfg = RecordConfig::from_settings(&settings, mode, 0);
            let pipe = PipelineHandle::start(cfg, state.audio_shared.clone()).map_err(|e| e.to_string())?;
            let snap = begin(&pipe)?;
            *state.pipeline.lock().unwrap() = Some(pipe);
            snap
        }
    };

    // Apply optional capture hiding ONLY if user turned on `hide_from_capture` (otherwise keep visible on Discord).
    if let Some(w) = app.get_webview_window("main") {
        apply_window_capture_visibility(&w, settings.hide_from_capture);
        if settings.zero_overhead_mode {
            state.reopen_window.store(true, Ordering::Relaxed);
            let _ = w.destroy();
        }
    }

    state.notifier.notify(
        NotifyKind::Start,
        tr(Text::NoteStarted),
        match &snap.encoder_label {
            Some(e) => format!("{e} · {} FPS", snap.fps),
            None => format!("{} FPS", snap.fps),
        },
    );
    sync_tray(app);
    Ok(snap)
}

#[derive(Serialize, Clone)]
struct FinishedDto {
    path: String,
    folder: String,
    size_mb: f64,
    duration_secs: f64,
    frames_dropped: u64,
    warning: Option<String>,
}

fn do_stop_recording(app: &AppHandle) -> Result<FinishedDto, String> {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();

    // Finishing a long file can take seconds: take what is needed out of the slot and
    // release it first, or every status query (and with it the window) would freeze.
    let mut slot = state.pipeline.lock().unwrap();
    let Some(pipe) = slot.as_ref().filter(|p| p.is_recording()) else {
        return Err(tr(Text::NotRecording).into());
    };
    let capture_error = pipe.snapshot().error;
    let result = if pipe.is_replay_armed() && capture_error.is_none() {
        let pending = pipe.request_stop();
        drop(slot);
        pending.and_then(|rx| rx.recv().map_err(|_| anl_core::Error::msg(tr(Text::StopFailed)))?)
    } else {
        let taken = slot.take();
        drop(slot);
        match taken {
            Some(p) => p.stop_recording_and_shutdown(),
            None => return Err(tr(Text::NotRecording).into()),
        }
    };
    let res = match result {
        Ok(r) => r,
        Err(e) => {
            state.ensure_idle_meters(app);
            sync_tray(app);
            return Err(e.to_string());
        }
    };

    let codec_str = res.session.encoder.codec.label();
    let _ = state.library.index_file(
        &res.final_path,
        &res.folder,
        res.stats.duration_secs,
        res.session.width,
        res.session.height,
        codec_str,
        false,
    );

    let dto = FinishedDto {
        path: res.final_path.display().to_string(),
        folder: res.folder,
        size_mb: res.final_size_bytes as f64 / 1_048_576.0,
        duration_secs: res.stats.duration_secs,
        frames_dropped: res.stats.frames_dropped,
        warning: match (capture_error, res.warning) {
            (Some(e), Some(w)) => Some(format!("{e}; {w}")),
            (e, w) => e.or(w),
        },
    };

    let saved = fill(Text::NoteSavedSize, &[&dto.folder, &decimal(dto.size_mb)]);
    state.notifier.notify(
        NotifyKind::Stop,
        tr(Text::NoteStopped),
        match &dto.warning {
            Some(w) => format!("{saved}\n{w}"),
            None => saved,
        },
    );

    if state.reopen_window.swap(false, Ordering::Relaxed) && !fullscreen_app_active() {
        show_or_create_main_window(app);
    } else if let Some(w) = app.get_webview_window("main") {
        // Restore normal Discord-visible display affinity as soon as recording stops.
        apply_window_capture_visibility(&w, false);
    }
    state.ensure_idle_meters(app);
    sync_tray(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("recording-finished", &dto);
    }
    Ok(dto)
}

fn handle_capture_failure(app: &AppHandle, reason: &str) {
    let state = app.state::<AppState>();
    log::error!("capture ended by itself: {reason}");
    if do_stop_recording(app).is_ok() {
        return; // the saved file and the reason were announced together
    }
    // Only instant replay was running.
    let _guard = state.action_lock.lock().unwrap();
    let pipe = state.pipeline.lock().unwrap().take_if(|p| p.snapshot().error.is_some());
    if let Some(p) = pipe {
        p.shutdown();
        state.notifier.notify(NotifyKind::Info, tr(Text::NoteReplayStopped), reason);
        state.ensure_idle_meters(app);
        sync_tray(app);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.emit("hotkey-error", reason);
        }
    }
}

fn do_toggle_pause(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();
    let slot = state.pipeline.lock().unwrap();
    let Some(pipe) = slot.as_ref() else {
        return Err(tr(Text::NotRecording).into());
    };
    if !pipe.is_recording() {
        return Err(tr(Text::NotRecording).into());
    }
    let next = !pipe.is_paused();
    pipe.set_paused(next);
    drop(slot);
    log::info!("[STATE] Recording {}", if next { "PAUSED" } else { "RESUMED" });
    state.notifier.notify(
        NotifyKind::Pause,
        tr(if next { Text::NotePaused } else { Text::NoteResumed }),
        tr(if next { Text::NotePausedHint } else { Text::NoteResumedHint }),
    );
    sync_tray(app);
    Ok(next)
}

fn do_arm_replay(app: &AppHandle, mode_opt: Option<CaptureMode>, duration_secs: u32) -> Result<EngineSnapshot, String> {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();
    let res = arm_replay_locked(app, &state, mode_opt, duration_secs);
    if res.is_err() {
        state.ensure_idle_meters(app);
    }
    res
}

fn arm_replay_locked(
    app: &AppHandle,
    state: &AppState,
    mode_opt: Option<CaptureMode>,
    duration_secs: u32,
) -> Result<EngineSnapshot, String> {
    if let Some(m) = mode_opt {
        *state.active_mode.lock().unwrap() = m;
    }
    let dur = duration_secs.clamp(15, 600);
    {
        let mut s = state.settings.lock().unwrap();
        s.replay.enabled = true;
        s.replay.duration_secs = dur;
        let _ = s.save(&state.settings_path);
    }
    let settings = state.settings.lock().unwrap().clone();
    let mode = state.active_mode.lock().unwrap().clone();
    state.audio_shared.apply_config(&settings.audio);

    if let Some(m) = state.idle_meters.lock().unwrap().take() {
        m.stop();
    }

    let running = state.pipeline.lock().unwrap().as_ref().map(|p| {
        p.set_replay(true, dur);
        p.snapshot()
    });
    let snap = match running {
        Some(s) => s,
        None => {
            let cfg = RecordConfig::from_settings(&settings, mode, dur);
            let pipe = PipelineHandle::start(cfg, state.audio_shared.clone()).map_err(|e| e.to_string())?;
            pipe.set_replay(true, dur);
            let snap = pipe.snapshot();
            *state.pipeline.lock().unwrap() = Some(pipe);
            snap
        }
    };
    state
        .notifier
        .notify(NotifyKind::Info, tr(Text::NoteReplayOn), fill(Text::NoteReplayOnHint, &[&dur]));
    sync_tray(app);
    Ok(snap)
}

fn do_disarm_replay(app: &AppHandle) -> Result<EngineSnapshot, String> {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();
    {
        let mut s = state.settings.lock().unwrap();
        s.replay.enabled = false;
        let _ = s.save(&state.settings_path);
    }
    let finished = {
        let mut slot = state.pipeline.lock().unwrap();
        if let Some(p) = slot.as_ref() {
            p.set_replay(false, 0);
        }
        slot.take_if(|p| !p.is_recording())
    };
    if let Some(p) = finished {
        p.shutdown();
    }
    state.ensure_idle_meters(app);
    sync_tray(app);
    Ok(state.snapshot())
}

/// The clip key: marks this moment in the running recording, and saves a clip when Instant Replay is on.
fn do_clip_key(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (recording, marked, armed) = match state.pipeline.lock().unwrap().as_ref() {
        Some(p) if p.is_recording() => (true, p.mark(), p.is_replay_armed()),
        Some(p) => (false, None, p.is_replay_armed()),
        None => (false, None, false),
    };
    let note = marked.map(|at| fill(Text::NoteMarked, &[&clock(at)]));
    if let (Some(at), Some(w)) = (marked, app.get_webview_window("main")) {
        let _ = w.emit("moment-marked", at);
        let _ = w.emit("engine-status", state.snapshot());
    }
    match note {
        note if armed => do_save_clip(app, note).map(|_| ()),
        Some(note) => {
            log::info!("[STATE] {note}");
            state.notifier.notify(NotifyKind::Mark, note, tr(Text::NoteMarkedHint));
            Ok(())
        }
        None => Err(tr(if recording { Text::NotRecording } else { Text::ReplayOff }).into()),
    }
}

/// `note` is shown below the clip's details.
fn do_save_clip(app: &AppHandle, note: Option<String>) -> Result<ClipResult, String> {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().clone();
    // Queue the clip save under the lock, then release the lock IMMEDIATELY before waiting on disk muxing!
    let rrx = {
        let slot = state.pipeline.lock().unwrap();
        let Some(pipe) = slot.as_ref() else {
            return Err(tr(Text::ReplayOff).into());
        };
        if !pipe.is_replay_armed() {
            return Err(tr(Text::ReplayOff).into());
        }
        pipe.start_save_clip(&settings.output_dir, settings.auto_organize_by_game)
            .map_err(|e| e.to_string())?
    };
    let clip = rrx
        .recv()
        .map_err(|_| tr(Text::ClipFailed).to_string())?
        .map_err(|e| e.to_string())?;

    let _ = state.library.index_file(
        Path::new(&clip.path),
        &clip.folder,
        clip.duration_secs,
        clip.width,
        clip.height,
        &clip.codec,
        true,
    );
    let info = fill(Text::NoteClipInfo, &[&clip.folder, &decimal(clip.size_mb), &format_args!("{:.0}", clip.duration_secs)]);
    state.notifier.notify(
        NotifyKind::Clip,
        tr(Text::NoteClipSaved),
        match note {
            Some(n) => format!("{info}\n{n}"),
            None => info,
        },
    );
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("clip-saved", &clip);
    }
    Ok(clip)
}

fn do_toggle_mic_mute(app: &AppHandle) {
    let state = app.state::<AppState>();
    let next = !state.audio_shared.mic_muted.load(Ordering::Relaxed);
    state.audio_shared.mic_muted.store(next, Ordering::Relaxed);
    {
        let mut s = state.settings.lock().unwrap();
        s.audio.mic_muted = next;
        let _ = s.save(&state.settings_path);
    }
    state.notifier.notify(
        if next { NotifyKind::MicMuted } else { NotifyKind::MicUnmuted },
        tr(if next { Text::NoteMicOff } else { Text::NoteMicOn }),
        tr(Text::NoteMicHint),
    );
    sync_tray(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("audio-levels", state.audio_shared.levels());
    }
}

fn handle_hotkey_or_tray(app: AppHandle, action: &str) {
    let action = action.to_string();
    log::info!("[HOTKEY/TRAY] Dispatching action: {action}");
    std::thread::spawn(move || match action.as_str() {
        "show" => show_or_create_main_window(&app),
        "toggle_record" => {
            let is_rec = app.state::<AppState>().snapshot().recording;
            let res = if is_rec {
                do_stop_recording(&app).map(|_| ())
            } else {
                do_start_recording(&app, None).map(|_| ())
            };
            if let Err(e) = res {
                log::warn!("[HOTKEY] toggle_record error: {e}");
                app.state::<AppState>()
                    .notifier
                    .notify(NotifyKind::Info, tr(Text::NoteRecordFailed), e.clone());
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.emit("hotkey-error", &e);
                }
            }
        }
        "toggle_pause" => {
            if let Err(e) = do_toggle_pause(&app) {
                log::warn!("[HOTKEY] toggle_pause ignored: {e}");
                app.state::<AppState>()
                    .notifier
                    .notify(NotifyKind::Info, tr(Text::NotePauseFailed), e.clone());
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.emit("hotkey-error", &e);
                }
            }
        }
        "save_clip" => {
            if let Err(e) = do_clip_key(&app) {
                log::warn!("[HOTKEY] save_clip error: {e}");
                app.state::<AppState>()
                    .notifier
                    .notify(NotifyKind::Info, tr(Text::NoteClipFailed), e.clone());
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.emit("hotkey-error", &e);
                }
            }
        }
        "toggle_mic" => do_toggle_mic_mute(&app),
        "quit" => {
            // Not on the main thread: an unfinished stop needs it to update the window and tray.
            let app = app.clone();
            std::thread::spawn(move || {
                let state = app.state::<AppState>();
                let _guard = state.action_lock.lock().unwrap();
                let pipe = state.pipeline.lock().unwrap().take();
                if let Some(pipe) = pipe {
                    pipe.shutdown();
                }
                state.flush_settings();
                if let Some(m) = state.idle_meters.lock().unwrap().take() {
                    m.stop();
                }
                app.exit(0);
            });
        }
        _ => {}
    });
}

/// True if the app keeps running without its window.
fn stays_in_tray(app: &AppHandle) -> bool {
    let snap = app.state::<AppState>().snapshot();
    snap.recording || snap.replay_armed || autostart::enabled(app)
}

/// The window was closed while a recording was being written: leave once the file is complete.
fn close_when_done(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _guard = state.action_lock.lock().unwrap();
    if let Some(m) = state.idle_meters.lock().unwrap().take() {
        m.stop();
    }
    if !stays_in_tray(app) {
        app.exit(0);
    } else if let Some(w) = app.get_webview_window("main") {
        let _ = w.destroy();
    }
}

// ─────────────────────────── Tauri IPC Commands ───────────────────────────

#[derive(Serialize)]
struct MonitorDto {
    index: u32,
    name: String,
    width: u32,
    height: u32,
    gpu: String,
    encoder: Option<String>,
}

#[derive(Serialize)]
struct SystemInfo {
    gpus: Vec<String>,
    monitors: Vec<MonitorDto>,
    encoders: Vec<String>,
    codecs_available: Vec<Codec>,
    audio_devices: AudioDevices,
    hotkey_warnings: Vec<String>,
}

#[tauri::command(async)]
fn system_info(state: tauri::State<AppState>) -> Result<SystemInfo, String> {
    let gpus = enumerate_adapters()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(_, n, _)| n)
        .collect();
    let avail = available_encoders();
    let preferred_codec = state.settings.lock().unwrap().codec;
    let monitors = enumerate_outputs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .enumerate()
        .map(|(i, o)| MonitorDto {
            index: i as u32,
            name: o.device_name.trim_start_matches("\\\\.\\").to_string(),
            width: o.width,
            height: o.height,
            encoder: select_encoder(&avail, o.vendor_id, preferred_codec).ok().map(label),
            gpu: o.adapter_name,
        })
        .collect();
    let mut codecs_available = Vec::new();
    for c in Codec::PREFERENCE {
        if avail.iter().any(|e| e.codec == c) {
            codecs_available.push(c);
        }
    }
    Ok(SystemInfo {
        gpus,
        monitors,
        encoders: avail.iter().map(|e| label(*e)).collect(),
        codecs_available,
        audio_devices: enumerate_audio_devices(),
        hotkey_warnings: state.hotkey_warnings.lock().unwrap().clone(),
    })
}

#[tauri::command(async)]
fn get_settings(state: tauri::State<AppState>) -> AppSettings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command(async)]
fn save_settings(app: AppHandle, state: tauri::State<AppState>, settings: AppSettings) -> Result<Vec<String>, String> {
    let old_hk = state.settings.lock().unwrap().hotkeys.clone();
    let old_audio = state.settings.lock().unwrap().audio.clone();
    settings.save(&state.settings_path).map_err(|e| e.to_string())?;
    state.audio_shared.apply_config(&settings.audio);
    state
        .notifier
        .configure(settings.show_notifications, settings.notification_sounds);
    *state.settings.lock().unwrap() = settings.clone();

    let language = lang::resolve(settings.language);
    let translated = language != i18n::lang();
    if translated {
        i18n::set_lang(language);
        translate_tray(&app);
    }

    // The warnings are kept as text, so a new language needs them again as well.
    let warnings = if translated || old_hk != settings.hotkeys {
        let w = state
            .hotkeys
            .lock()
            .unwrap()
            .as_ref()
            .map(|hk| hk.rebind(settings.hotkeys.clone()))
            .unwrap_or_default();
        *state.hotkey_warnings.lock().unwrap() = w.clone();
        w
    } else {
        state.hotkey_warnings.lock().unwrap().clone()
    };

    if old_audio.system_device_id != settings.audio.system_device_id
        || old_audio.mic_device_id != settings.audio.mic_device_id
        || old_audio.capture_system != settings.audio.capture_system
        || old_audio.capture_mic != settings.audio.capture_mic
    {
        if let Some(m) = state.idle_meters.lock().unwrap().take() {
            m.stop();
        }
        state.ensure_idle_meters(&app);
    }

    sync_window_capture_visibility(&app);
    sync_tray(&app);
    Ok(warnings)
}

#[tauri::command]
fn ui_language() -> Lang {
    i18n::lang()
}

#[tauri::command(async)]
fn get_autostart(app: AppHandle) -> bool {
    autostart::enabled(&app)
}

/// Returns what Windows has stored afterwards.
#[tauri::command(async)]
fn set_autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    autostart::set(&app, on).map_err(|e| fill(Text::AutostartFailed, &[&e]))?;
    Ok(autostart::enabled(&app))
}

#[tauri::command]
fn set_hotkeys_suspended(state: tauri::State<AppState>, suspended: bool) {
    if let Some(hk) = state.hotkeys.lock().unwrap().as_ref() {
        hk.set_suspended(suspended);
    }
}

#[tauri::command]
fn set_active_view(state: tauri::State<AppState>, view: String) {
    state
        .audio_shared
        .poll_app_meters
        .store(view == "mixer", Ordering::Relaxed);
}

#[derive(Serialize)]
struct ProfileDto {
    id: &'static str,
    label: &'static str,
    cq: u32,
    maxrate_kbps: u32,
    est_mb_per_min: u32,
}

#[tauri::command(async)]
fn get_profiles(monitor: u32, fps: u32, codec: Option<Codec>) -> Result<Vec<ProfileDto>, String> {
    let outs = enumerate_outputs().map_err(|e| e.to_string())?;
    let o = outs.get(monitor as usize).or_else(|| outs.first()).ok_or(tr(Text::NoMonitor))?;
    let resolved_codec = select_encoder(anl_engine::encoders_for_vendor(o.vendor_id), o.vendor_id, codec)
        .map(|c| c.codec)
        .unwrap_or(Codec::Hevc);
    Ok([
        ("light", Profile::Light),
        ("compact", Profile::UltraCompact),
        ("balanced", Profile::Balanced),
        ("hq", Profile::HighQuality),
    ]
    .into_iter()
    .map(|(id, p)| {
        let (w, h) = p.output_size(o.width, o.height);
        let rc = p.rate_control(resolved_codec, w, h, fps);
        let est_mb_per_min = ((rc.maxrate_kbps as f64 * 0.38) * 60.0 / 8000.0).round().max(3.0) as u32;
        ProfileDto { id, label: p.label(), cq: rc.cq, maxrate_kbps: rc.maxrate_kbps, est_mb_per_min }
    })
    .collect())
}

#[tauri::command(async)]
fn list_windows(with_previews: Option<bool>) -> Vec<WindowInfo> {
    list_capturable_windows(with_previews.unwrap_or(true))
}

#[tauri::command(async)]
fn pick_capture_region(app: AppHandle) -> Result<Option<PickedRegion>, String> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    std::thread::sleep(Duration::from_millis(120));
    let res = pick_region().map_err(|e| e.to_string());
    if let Some(w) = app.get_webview_window("main") {
        sync_window_capture_visibility(&app);
        let _ = w.show();
        let _ = w.set_focus();
    }
    res
}

#[tauri::command(async)]
fn list_audio_apps() -> Vec<AudioAppInfo> {
    enumerate_audio_apps(true)
}

#[derive(Deserialize)]
struct QuickAudioToggle {
    target: String,
    value: bool,
}

#[tauri::command(async)]
fn set_audio_toggle(app: AppHandle, state: tauri::State<AppState>, args: QuickAudioToggle) -> AudioLevels {
    {
        let mut s = state.settings.lock().unwrap();
        match args.target.as_str() {
            "system_muted" => s.audio.system_muted = args.value,
            "mic_muted" => s.audio.mic_muted = args.value,
            "mic_noise_suppression" => s.audio.mic_noise_suppression = args.value,
            "mic_limiter" => s.audio.mic_limiter = args.value,
            "per_app_mixer" => s.audio.per_app_mixer = args.value,
            _ => {}
        }
        state.audio_shared.apply_config(&s.audio);
        let _ = s.save(&state.settings_path);
    }
    sync_tray(&app);
    state.audio_shared.levels()
}

#[tauri::command(async)]
fn set_master_volume(state: tauri::State<AppState>, target: String, volume: f32) {
    let v = volume.clamp(0.0, 1.5);
    let mut s = state.settings.lock().unwrap();
    match target.as_str() {
        "system" => s.audio.system_volume = v,
        "mic" => s.audio.mic_volume = v,
        _ => return,
    }
    state.audio_shared.apply_config(&s.audio);
    state.settings_dirty.store(true, Ordering::Relaxed);
}

#[tauri::command(async)]
fn set_app_audio_rule(state: tauri::State<AppState>, app_key: String, volume: f32, muted: bool) {
    let rule = AppAudioRule { volume: volume.clamp(0.0, 1.5), muted };
    let key = app_key.to_ascii_lowercase();
    state.audio_shared.set_app_rule(&key, rule.clone());
    let mut s = state.settings.lock().unwrap();
    s.audio.app_rules.insert(key, rule);
    state.settings_dirty.store(true, Ordering::Relaxed);
}

#[tauri::command(async)]
fn start_recording(
    app: AppHandle,
    mode: CaptureMode,
    profile: Option<Profile>,
    fps: Option<u32>,
    codec: Option<Option<Codec>>,
) -> Result<EngineSnapshot, String> {
    {
        let state = app.state::<AppState>();
        let mut s = state.settings.lock().unwrap();
        if let Some(p) = profile {
            s.profile = p;
        }
        if let Some(f) = fps {
            s.fps = f.clamp(15, 240);
        }
        if let Some(c) = codec {
            s.codec = c;
        }
        let _ = s.save(&state.settings_path);
    }
    do_start_recording(&app, Some(mode))
}

#[tauri::command(async)]
fn stop_recording(app: AppHandle) -> Result<FinishedDto, String> {
    do_stop_recording(&app)
}

#[tauri::command(async)]
fn toggle_pause(app: AppHandle) -> Result<bool, String> {
    do_toggle_pause(&app)
}

#[tauri::command(async)]
fn arm_replay(app: AppHandle, mode: CaptureMode, duration_secs: u32) -> Result<EngineSnapshot, String> {
    do_arm_replay(&app, Some(mode), duration_secs)
}

#[tauri::command(async)]
fn disarm_replay(app: AppHandle) -> Result<EngineSnapshot, String> {
    do_disarm_replay(&app)
}

#[tauri::command(async)]
fn save_clip(app: AppHandle) -> Result<ClipResult, String> {
    do_save_clip(&app, None)
}

#[tauri::command(async)]
fn engine_status(state: tauri::State<AppState>) -> EngineSnapshot {
    state.snapshot()
}

#[tauri::command(async)]
fn audio_levels(state: tauri::State<AppState>) -> AudioLevels {
    state.audio_shared.levels()
}

#[tauri::command(async)]
fn list_recordings(state: tauri::State<AppState>, limit: Option<usize>) -> Vec<RecordingEntry> {
    let dir = state.settings.lock().unwrap().output_dir.clone();
    state.library.sync_and_list(&dir, limit.unwrap_or(100))
}

fn checked_video_path(state: &AppState, path: &str) -> Result<PathBuf, String> {
    let root = std::fs::canonicalize(&state.settings.lock().unwrap().output_dir).map_err(|e| e.to_string())?;
    let p = std::fs::canonicalize(Path::new(path)).map_err(|e| e.to_string())?;
    let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !p.starts_with(&root) || (ext != "mp4" && ext != "mkv") {
        return Err(tr(Text::OutsideFolder).into());
    }
    Ok(p)
}

#[tauri::command(async)]
fn get_playback_source(state: tauri::State<AppState>, path: String) -> Result<PlaybackSource, String> {
    let p = checked_video_path(&state, &path)?;
    Ok(state.media_server.register(&p))
}

#[tauri::command(async)]
fn open_folder(state: tauri::State<AppState>, path: String) -> Result<(), String> {
    let p = checked_video_path(&state, &path)?;
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", p.display().to_string().trim_start_matches("\\\\?\\")))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command(async)]
fn play_recording(state: tauri::State<AppState>, path: String) -> Result<(), String> {
    let p = checked_video_path(&state, &path)?;
    let clean = p.display().to_string().trim_start_matches("\\\\?\\").to_string();
    std::process::Command::new("cmd")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/C", "start", "", &clean])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command(async)]
fn delete_recording(state: tauri::State<AppState>, path: String) -> Result<(), String> {
    let p = checked_video_path(&state, &path)?;
    state.library.remove_entry(&p);
    std::fs::remove_file(p).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn export_h264(state: tauri::State<AppState>, path: String) -> Result<TranscodeResult, String> {
    let p = checked_video_path(&state, &path)?;
    let res = export_h264_compat(&p).map_err(|e| e.to_string())?;
    let dir = state.settings.lock().unwrap().output_dir.clone();
    let _ = state.library.sync_and_list(&dir, 1);
    Ok(res)
}

#[tauri::command(async)]
fn optimize_av1(state: tauri::State<AppState>, path: String) -> Result<TranscodeResult, String> {
    let p = checked_video_path(&state, &path)?;
    let res = optimize_svt_av1(&p).map_err(|e| e.to_string())?;
    let dir = state.settings.lock().unwrap().output_dir.clone();
    let _ = state.library.sync_and_list(&dir, 1);
    Ok(res)
}

#[tauri::command(async)]
fn pick_output_folder() -> Result<Option<String>, String> {
    // Without the UTF-8 line, letters like ğ, í or é in the chosen path would be lost.
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{}'; if($d.ShowDialog() -eq 'OK'){{ Write-Output $d.SelectedPath }}",
        tr(Text::PickFolder).replace('\'', "''")
    );
    let out = std::process::Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-STA", "-Command", &script])
        .output()
        .map_err(|e| e.to_string())?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if s.is_empty() { None } else { Some(s) })
}

fn main() {
    let is_self_test = std::env::args().any(|a| a == "--self-test");
    let quiet = std::env::args().any(|a| a == autostart::QUIET_ARG);

    // Enforce single instance BEFORE unpacking FFmpeg or starting WebView2:
    // if already running, wake & restore the primary window and exit immediately!
    let _single_instance_guard = if !is_self_test {
        match acquire_single_instance(quiet) {
            Some(guard) => Some(guard),
            None => std::process::exit(0),
        }
    } else {
        None
    };
    let wake_event_raw = _single_instance_guard.as_ref().map(|g| g.wake_event_raw).unwrap_or(0);

    let rt_dir = match bootstrap::init_runtime() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("AnL Record runtime init failed: {e}");
            std::process::exit(1);
        }
    };

    if is_self_test {
        let encs: Vec<String> = available_encoders().iter().map(|e| label(*e)).collect();
        let report = serde_json::json!({
            "ok": !encs.is_empty(),
            "runtime_dir": rt_dir.map(|p| p.display().to_string()),
            "encoders": encs,
            "monitors": enumerate_outputs().map(|m| m.len()).unwrap_or(0),
            "audio_apps": enumerate_audio_apps(false).len(),
        });
        if let Some(p) = std::env::args().skip_while(|a| a != "--self-test-out").nth(1) {
            let _ = std::fs::write(p, report.to_string());
        }
        std::process::exit(if !encs.is_empty() { 0 } else { 2 });
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let state = AppState::new();

    tauri::Builder::default()
        .manage(state)
        .manage(update::UpdateState::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();

            // 1. The window. Started with Windows, the app waits next to the clock without one.
            if !quiet {
                show_or_create_main_window(&handle);
            }
            autostart::repair(&handle);

            // 1b. Single-instance wakeup listener (0% CPU while sleeping; restores minimized or tray window).
            if wake_event_raw != 0 {
                let h_wake = handle.clone();
                std::thread::Builder::new()
                    .name("anl-single-inst".into())
                    .spawn(move || {
                        let ev = HANDLE(wake_event_raw as *mut _);
                        loop {
                            let r = unsafe { WaitForSingleObject(ev, INFINITE) };
                            if r.0 != 0 {
                                break;
                            }
                            log::info!("[SINGLE-INSTANCE] Second launch detected -> restoring existing window");
                            let h_ui = h_wake.clone();
                            let _ = h_wake.run_on_main_thread(move || {
                                show_or_create_main_window(&h_ui);
                            });
                        }
                    })
                    .ok();
            }

            let h_clean = handle.clone();
            std::thread::spawn(move || update::clean_up(&h_clean));

            // 2. System Tray
            let h_tray = handle.clone();
            setup_tray(&handle, move |_a, id| handle_hotkey_or_tray(h_tray.clone(), id))?;

            // 3. Global Low-Level Keyboard Hook Hotkeys (WH_KEYBOARD_LL)
            let init_hk = handle.state::<AppState>().settings.lock().unwrap().hotkeys.clone();
            let h_hk = handle.clone();
            let (hk_mgr, hk_warns) = HotkeyManager::start(init_hk, move |act| {
                let id = match act {
                    HotkeyAction::ToggleRecord => "toggle_record",
                    HotkeyAction::TogglePause => "toggle_pause",
                    HotkeyAction::SaveClip => "save_clip",
                    HotkeyAction::ToggleMuteMic => "toggle_mic",
                };
                handle_hotkey_or_tray(h_hk.clone(), id);
            });
            *handle.state::<AppState>().hotkeys.lock().unwrap() = Some(hk_mgr);
            *handle.state::<AppState>().hotkey_warnings.lock().unwrap() = hk_warns;

            // 4. Start idle VU meters while main window is open (auto-pauses when unfocused).
            handle.state::<AppState>().ensure_idle_meters(&handle);

            // 4b. Auto-arm Instant Replay on startup if user previously left it enabled.
            let auto_replay = {
                let st = handle.state::<AppState>();
                let s = st.settings.lock().unwrap();
                if s.replay.enabled { Some(s.replay.duration_secs) } else { None }
            };
            if let Some(dur) = auto_replay {
                let h_rep = handle.clone();
                std::thread::Builder::new()
                    .name("anl-auto-replay".into())
                    .spawn(move || {
                        // Right after logon the screen or the sound may not be ready yet.
                        for wait_ms in if quiet { &[450, 5_000, 15_000][..] } else { &[450] } {
                            std::thread::sleep(Duration::from_millis(*wait_ms));
                            match do_arm_replay(&h_rep, None, dur) {
                                Ok(_) => break,
                                Err(e) => log::warn!("auto-arm Instant Replay skipped: {e}"),
                            }
                        }
                    })
                    .ok();
            } else if quiet {
                let st = handle.state::<AppState>();
                let key = st.settings.lock().unwrap().hotkeys.record.clone();
                let hint = if key.is_empty() { String::new() } else { fill(Text::NoteReadyHint, &[&key]) };
                st.notifier.notify(NotifyKind::Ready, tr(Text::NoteReady), hint);
            }

            // 5. Adaptive low-overhead UI ticker:
            //    - Hidden / minimized: 0 IPC, sleeps 250 ms, pauses idle WASAPI polling.
            //    - Visible but unfocused (e.g. gaming): skips VU IPC, updates status ~1.5 Hz only if active.
            //    - Focused: ~12.5 Hz smooth VU meters + ~2 Hz engine status.
            let h_tick = handle.clone();
            std::thread::Builder::new()
                .name("anl-ui-tick".into())
                .spawn(move || {
                    let mut n = 0u64;
                    let mut ticks = 0u64;
                    let mut bars_live = true;
                    loop {
                        let st = h_tick.state::<AppState>();
                        ticks = ticks.wrapping_add(1);
                        if ticks % 8 == 0 {
                            st.flush_settings();
                        }
                        // Capture can end on its own (window closed, display unplugged):
                        // save what was recorded and say why instead of failing silently.
                        let failed = st.pipeline.try_lock().ok().and_then(|p| p.as_ref().and_then(|p| p.snapshot().error));
                        if let Some(reason) = failed {
                            handle_capture_failure(&h_tick, &reason);
                        }
                        let Some(w) = h_tick.get_webview_window("main") else {
                            st.audio_shared
                                .ui_visible
                                .store(false, Ordering::Relaxed);
                            std::thread::sleep(Duration::from_millis(300));
                            continue;
                        };
                        let visible = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true);
                        if !visible {
                            st.audio_shared
                                .ui_visible
                                .store(false, Ordering::Relaxed);
                            std::thread::sleep(Duration::from_millis(250));
                            continue;
                        }
                        let focused = w.is_focused().unwrap_or(false);
                        st.audio_shared
                            .ui_visible
                            .store(focused, Ordering::Relaxed);

                        n = n.wrapping_add(1);
                        if focused {
                            bars_live = true;
                            let _ = w.emit("audio-levels", st.audio_shared.levels());
                            if n % 6 == 0 {
                                let _ = w.emit("engine-status", st.snapshot());
                            }
                            std::thread::sleep(Duration::from_millis(80));
                        } else {
                            // Unfocused (background while gaming): no moving bars, but a sound
                            // problem must still be shown.
                            if n % 4 == 0 {
                                let mut lv = st.audio_shared.levels();
                                if bars_live || !lv.warnings.is_empty() {
                                    bars_live = !lv.warnings.is_empty();
                                    lv.system_peak = 0.0;
                                    lv.mic_peak = 0.0;
                                    lv.app_peaks.clear();
                                    let _ = w.emit("audio-levels", lv);
                                }
                                let snap = st.snapshot();
                                if snap.pipeline_running {
                                    let _ = w.emit("engine-status", snap);
                                }
                            }
                            std::thread::sleep(Duration::from_millis(160));
                        }
                    }
                })
                .ok();

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            system_info,
            get_settings,
            save_settings,
            ui_language,
            get_autostart,
            set_autostart,
            set_hotkeys_suspended,
            set_active_view,
            get_profiles,
            list_windows,
            pick_capture_region,
            list_audio_apps,
            set_audio_toggle,
            set_master_volume,
            set_app_audio_rule,
            start_recording,
            stop_recording,
            toggle_pause,
            arm_replay,
            disarm_replay,
            save_clip,
            engine_status,
            audio_levels,
            list_recordings,
            get_playback_source,
            open_folder,
            play_recording,
            delete_recording,
            export_h264,
            optimize_av1,
            pick_output_folder,
            update::check_update,
            update::install_update,
            update::postpone_update,
            update::whats_new,
            update::open_release,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if matches!(state.action_lock.try_lock(), Err(std::sync::TryLockError::WouldBlock)) {
                    api.prevent_close();
                    let _ = window.hide();
                    let app = app.clone();
                    std::thread::spawn(move || close_when_done(&app));
                    return;
                }
                if let Some(m) = state.idle_meters.lock().unwrap().take() {
                    m.stop();
                }
                if stays_in_tray(app) {
                    api.prevent_close();
                    let _ = window.destroy();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error building AnL Record")
        .run(|app, ev| {
            if let tauri::RunEvent::Exit = ev {
                app.state::<AppState>().flush_settings();
            } else if let tauri::RunEvent::ExitRequested { api, code, .. } = ev {
                // Without a code the last window was closed; with one the app was told to quit.
                let snap = app.state::<AppState>().snapshot();
                if snap.recording || snap.replay_armed || (code.is_none() && stays_in_tray(app)) {
                    api.prevent_exit();
                }
            }
        });
}
