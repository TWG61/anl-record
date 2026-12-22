//! In-app updates.
//!
//! Asks the address in `tauri.conf.json` (`plugins.updater.endpoints`) for a newer version,
//! downloads its installer, checks the signature and hands over to the installer, which
//! replaces the app and starts it again. Nothing is installed without the user's click.

use crate::AppState;
use anl_core::i18n::{tr, Text};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// The window is recreated after every recording; do not ask the server each time.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(3 * 60 * 60);

const RELEASES: &str = "https://github.com/anl61/anl-record/releases";

/// What is new in this version, written for its release (`scripts/yayinla.ps1` publishes the same file).
const OWN_NOTES: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/surumler/", env!("CARGO_PKG_VERSION"), ".json"));

/// Language ("en", "tr", ...) to the list of changes.
type Notes = HashMap<String, Vec<String>>;

/// The release file: the notes, and whether the version is announced at all.
#[derive(Default, Deserialize)]
struct Release {
    /// A quiet version opens no window: not when it is found, not after it is installed.
    #[serde(default)]
    quiet: bool,
    #[serde(flatten)]
    notes: Notes,
}

fn own_release() -> Release {
    serde_json::from_str(OWN_NOTES).unwrap_or_default()
}

#[derive(Default)]
pub struct UpdateState {
    found: Mutex<Option<(Instant, Option<Update>)>>,
    /// A verified installer that could not run yet because a recording had started.
    package: Mutex<Option<(String, Vec<u8>)>>,
    busy: AtomicBool,
    /// The version the user wants to install later; not asked again until the next start.
    later: Mutex<Option<String>>,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: Notes,
    /// Whether to ask the user now, in a window.
    ask: bool,
}

#[derive(Serialize)]
pub struct WhatsNew {
    version: &'static str,
    notes: Notes,
}

fn message(e: Error) -> String {
    log::warn!("update: {e}");
    let text = match e {
        Error::EmptyEndpoints => Text::UpdateNoAddress,
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => Text::UpdateNotTrusted,
        Error::ReleaseNotFound => Text::UpdateNoRelease,
        _ => Text::UpdateFailed,
    };
    tr(text).into()
}

/// Installers of earlier updates stay in the temp folder; remove them.
pub fn clean_up(app: &AppHandle) {
    let prefix = format!("{}-", app.package_info().name);
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && name.contains("-updater-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle, force: bool) -> Result<Option<UpdateInfo>, String> {
    let state = app.state::<UpdateState>();
    let known = state.found.lock().unwrap().clone().filter(|(at, _)| !force && at.elapsed() < ASK_AGAIN_AFTER);
    let update = match known {
        Some((_, u)) => u,
        None => {
            let app_exit = app.clone();
            let u = app
                .updater_builder()
                .configure_client(|c| c.connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(30)))
                .on_before_exit(move || app_exit.state::<AppState>().flush_settings())
                .build()
                .map_err(message)?
                .check()
                .await
                .map_err(message)?;
            *state.found.lock().unwrap() = Some((Instant::now(), u.clone()));
            u
        }
    };
    Ok(update.map(|u| {
        let st = app.state::<AppState>();
        let skipped = st.settings.lock().unwrap().skipped_update.as_ref() == Some(&u.version);
        let later = state.later.lock().unwrap().as_ref() == Some(&u.version);
        let quiet = u.raw_json.get("quiet").and_then(|q| q.as_bool()).unwrap_or(false);
        UpdateInfo {
            ask: force || !(quiet || skipped || later || st.snapshot().recording),
            notes: u.raw_json.get("notes_i18n").cloned().and_then(|n| serde_json::from_value(n).ok()).unwrap_or_default(),
            version: u.version,
        }
    }))
}

#[tauri::command]
pub fn postpone_update(state: tauri::State<UpdateState>, version: String) {
    *state.later.lock().unwrap() = Some(version);
}

/// Once, on the first start after an update: what the new version brings.
#[tauri::command]
pub fn whats_new(state: tauri::State<AppState>) -> Option<WhatsNew> {
    let own = own_release();
    (state.just_updated.swap(false, Ordering::Relaxed) && !own.quiet)
        .then(|| WhatsNew { version: env!("CARGO_PKG_VERSION"), notes: own.notes })
}

/// Shows the page of a version on GitHub in the browser.
#[tauri::command(async)]
pub fn open_release(version: String) -> Result<(), String> {
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        return Err(tr(Text::UpdateNoRelease).into());
    }
    crate::os::open_url(&format!("{RELEASES}/tag/v{version}"))
}

/// True when `now` is a higher version than `before`.
pub fn is_newer(now: &str, before: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(now) > parts(before)
}

/// Returns only when something went wrong: on success the app exits and the installer restarts it.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<UpdateState>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err(tr(Text::UpdateBusy).into());
    }
    let res = run_install(&app, &state).await;
    state.busy.store(false, Ordering::SeqCst);
    res
}

async fn run_install(app: &AppHandle, state: &UpdateState) -> Result<(), String> {
    if app.state::<AppState>().snapshot().recording {
        return Err(tr(Text::UpdateWhileRecording).into());
    }
    if app.state::<AppState>().jobs.busy() {
        return Err(tr(Text::UpdateWhileWorking).into());
    }
    let update = state.found.lock().unwrap().as_ref().and_then(|(_, u)| u.clone());
    let update = update.ok_or(tr(Text::UpdateNoRelease))?;

    let ready = state.package.lock().unwrap().take().filter(|(v, _)| *v == update.version);
    let bytes = match ready {
        Some((_, b)) => b,
        None => {
            let (mut got, mut shown) = (0u64, u64::MAX);
            update
                .download(
                    |n, total| {
                        got += n as u64;
                        let pct = total.filter(|t| *t > 0).map_or(0, |t| (got * 100 / t).min(99));
                        if pct != shown {
                            shown = pct;
                            let _ = app.emit("update-progress", pct);
                        }
                    },
                    || {},
                )
                .await
                .map_err(message)?
        }
    };

    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        // Held until the process ends, so no hotkey can start a recording in between.
        let _guard = st.action_lock.lock().unwrap();
        if st.snapshot().recording {
            *app.state::<UpdateState>().package.lock().unwrap() = Some((update.version.clone(), bytes));
            return Err(tr(Text::UpdateWhileRecording).into());
        }
        if st.jobs.busy() {
            *app.state::<UpdateState>().package.lock().unwrap() = Some((update.version.clone(), bytes));
            return Err(tr(Text::UpdateWhileWorking).into());
        }
        let _ = app.emit("update-progress", 100);
        // Instant replay starts again by itself after the restart.
        let pipe = st.pipeline.lock().unwrap().take();
        if let Some(p) = pipe {
            p.shutdown();
        }
        update.install(bytes).map_err(message)?;
        // Windows: the installer has already ended this process and starts the new version.
        // Linux: the new AppImage or package is in place; start it.
        st.flush_settings();
        #[cfg(target_os = "linux")]
        crate::os::restart_after_update(&app);
        #[allow(unreachable_code)]
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_notes_exist_in_every_language() {
        let notes = serde_json::from_str::<Release>(OWN_NOTES).unwrap().notes;
        for l in anl_core::i18n::Lang::ALL {
            let key = serde_json::to_value(l).unwrap().as_str().unwrap().to_string();
            assert!(notes.get(&key).is_some_and(|n| !n.is_empty() && n.iter().all(|s| !s.trim().is_empty())), "{key}");
        }
    }

    #[test]
    fn quiet_is_read_from_the_release_file() {
        let r: Release = serde_json::from_str(r#"{"quiet": true, "en": ["x"]}"#).unwrap();
        assert!(r.quiet && r.notes.len() == 1 && r.notes["en"] == ["x"]);
        assert!(!serde_json::from_str::<Release>(r#"{"en": ["x"]}"#).unwrap().quiet);
    }

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("0.5.10", "0.5.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.5.3", "0.5.3"));
        assert!(!is_newer("0.5.2", "0.5.3"));
    }
}
