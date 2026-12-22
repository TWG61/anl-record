//! What can be done with the saved videos: watching, deleting, copies, edits, and repairing
//! recordings that ended with a power cut.

use crate::{checked_video_path, holders, os, AppState};
use anl_core::i18n::{fill, tr, Text};
use anl_hud::NotifyKind;
use anl_library::{
    export_edit, make_copy, plain, remove_leftovers, repair, unfinished, CopyKind, EditPlan, EditPreview, JobInfo, JobKind,
    PlaybackSource, RecordingEntry, TranscodeResult,
};
use serde::Serialize;
use std::io;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State};

#[tauri::command(async)]
pub fn list_recordings(state: State<AppState>, limit: Option<usize>) -> Vec<RecordingEntry> {
    let dir = state.settings.lock().unwrap().output_dir.clone();
    let now = state.now_recording.lock().unwrap().clone();
    state.library.sync_and_list(&dir, limit.unwrap_or(100), now.as_deref())
}

#[tauri::command(async)]
pub fn get_playback_source(state: State<AppState>, path: String) -> Result<PlaybackSource, String> {
    let p = checked_video_path(&state, &path)?;
    Ok(state.media_server.register(&p))
}

#[tauri::command(async)]
pub fn open_folder(state: State<AppState>, path: String) -> Result<(), String> {
    os::reveal(&checked_video_path(&state, &path)?)
}

#[tauri::command(async)]
pub fn play_recording(state: State<AppState>, path: String) -> Result<(), String> {
    os::open(&checked_video_path(&state, &path)?)
}

// ─────────────────────────── Deleting ───────────────────────────

#[derive(Serialize)]
pub struct DeleteResult {
    done: bool,
    /// Other programs that have the video open; deleting it means closing them.
    used_by: Vec<String>,
}

/// Programs like a virus scanner hold a new file for a moment only.
fn remove(p: &Path, patience: Duration) -> io::Result<()> {
    let end = Instant::now() + patience;
    loop {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if holders::in_use(&e) && Instant::now() < end => std::thread::sleep(Duration::from_millis(60)),
            other => return other,
        }
    }
}

/// Deletes a video for good. Whatever this app is doing with it is ended first. If another
/// program has it open, its name comes back, and `force` closes that program.
#[tauri::command(async)]
pub fn delete_recording(state: State<AppState>, path: String, force: Option<bool>) -> Result<DeleteResult, String> {
    let done = Ok(DeleteResult { done: true, used_by: Vec::new() });
    if !Path::new(&path).exists() {
        state.library.remove_entry(Path::new(&path));
        return done;
    }
    let p = checked_video_path(&state, &path)?;
    if state.now_recording.lock().unwrap().as_ref().is_some_and(|n| n.file_stem() == p.file_stem()) {
        return Err(tr(Text::StillRecording).into());
    }
    state.jobs.stop_using(&p, Duration::from_secs(20));
    state.media_server.release(&p);

    let failed = |e: io::Error| fill(Text::DeleteFailed, &[&e]);
    if let Err(e) = remove(&p, Duration::from_millis(1500)) {
        if !holders::in_use(&e) {
            return Err(failed(e));
        }
        let found = holders::of(&p);
        let names = |closable: bool| {
            let mut names: Vec<String> = found.iter().filter(|h| h.closable || !closable).map(|h| h.name.clone()).collect();
            names.sort();
            names.dedup();
            names
        };
        let used_by = names(true);
        if used_by.is_empty() {
            let others = names(false);
            return Err(if others.is_empty() { failed(e) } else { fill(Text::DeleteInUse, &[&others.join(", ")]) });
        }
        if force != Some(true) {
            return Ok(DeleteResult { done: false, used_by });
        }
        let mut res = if holders::ask_to_close(&found) { remove(&p, Duration::from_secs(3)) } else { Err(e) };
        if res.as_ref().is_err_and(holders::in_use) {
            holders::end(&found);
            res = remove(&p, Duration::from_secs(3));
        }
        res.map_err(failed)?;
    }
    state.library.remove_entry(&p);
    done
}

// ─────────────────────────── Copies and edits ───────────────────────────

/// Lets the window know at once; between these moments the ticker tells the progress.
fn tell_jobs(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("jobs", app.state::<AppState>().jobs.list());
    }
}

/// The window was closed while a video was still being made: leave now that it is done.
fn after_job(app: &AppHandle) {
    let state = app.state::<AppState>();
    tell_jobs(app);
    if !state.jobs.busy() && state.leave_after_jobs.swap(false, Ordering::Relaxed) && !crate::stays_in_tray(app) {
        app.exit(0);
    }
}

fn copy(app: &AppHandle, path: &str, kind: CopyKind, job: JobKind) -> Result<Option<TranscodeResult>, String> {
    let state = app.state::<AppState>();
    let p = checked_video_path(&state, path)?;
    if state.jobs.list().iter().any(|j| j.kind == job && j.path == plain(&p)) {
        return Err(tr(Text::AlreadyWorking).into());
    }
    let res = make_copy(&state.jobs, &p, kind).map_err(|e| e.to_string());
    after_job(app);
    res
}

/// Nothing comes back if the user stopped it.
#[tauri::command(async)]
pub fn export_h264(app: AppHandle, path: String) -> Result<Option<TranscodeResult>, String> {
    copy(&app, &path, CopyKind::Share, JobKind::Share)
}

#[tauri::command(async)]
pub fn optimize_av1(app: AppHandle, path: String) -> Result<Option<TranscodeResult>, String> {
    copy(&app, &path, CopyKind::Small, JobKind::Small)
}

fn checked_plan(state: &AppState, mut plan: EditPlan) -> Result<EditPlan, String> {
    for c in &mut plan.clips {
        c.path = checked_video_path(state, &c.path.to_string_lossy())?;
    }
    plan.checked().map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn edit_preview(state: State<AppState>, plan: EditPlan) -> Result<EditPreview, String> {
    Ok(state.media_server.preview(checked_plan(&state, plan)?))
}

#[tauri::command(async)]
pub fn edit_export(app: AppHandle, plan: EditPlan, quick: bool) -> Result<Option<TranscodeResult>, String> {
    let state = app.state::<AppState>();
    let plan = checked_plan(&state, plan)?;
    let res = export_edit(&state.jobs, plan, quick).map_err(|e| e.to_string());
    after_job(&app);
    res
}

#[tauri::command(async)]
pub fn list_jobs(state: State<AppState>) -> Vec<JobInfo> {
    state.jobs.list()
}

#[tauri::command(async)]
pub fn cancel_job(state: State<AppState>, id: u64) {
    state.jobs.stop(id);
}

// ─────────────────────────── Recordings that ended too early ───────────────────────────

/// Once per start, in the background: finishes what a power cut or a crash left behind.
pub fn repair_unfinished(app: &AppHandle, started: SystemTime) {
    let state = app.state::<AppState>();
    let (dir, keep) = {
        let s = state.settings.lock().unwrap();
        (s.output_dir.clone(), s.keep_mkv)
    };
    remove_leftovers(&dir);
    for p in unfinished(&dir, started) {
        log::info!("repairing {}", p.display());
        match repair(&state.jobs, &p, keep) {
            Ok(Some(mp4)) => {
                if !keep {
                    state.library.remove_entry(&p);
                }
                let name = mp4.file_name().unwrap_or_default().to_string_lossy().into_owned();
                state.notifier.notify(NotifyKind::Info, tr(Text::NoteRepaired), name);
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.emit("recordings-changed", ());
                }
            }
            Ok(None) => {}
            Err(e) => log::warn!("{} could not be repaired: {e}", p.display()),
        }
    }
    after_job(app);
}
