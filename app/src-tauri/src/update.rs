//! In-app updates.
//!
//! Asks the address in `tauri.conf.json` (`plugins.updater.endpoints`) for a newer version,
//! downloads its installer, checks the signature and hands over to the installer, which
//! replaces the app and starts it again. Nothing is installed without the user's click.

use crate::AppState;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// The window is recreated after every recording; do not ask the server each time.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(3 * 60 * 60);

#[derive(Default)]
pub struct UpdateState {
    found: Mutex<Option<(Instant, Option<Update>)>>,
    /// A verified installer that could not run yet because a recording had started.
    package: Mutex<Option<(String, Vec<u8>)>>,
    busy: AtomicBool,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

fn message(e: Error) -> String {
    log::warn!("update: {e}");
    match e {
        Error::EmptyEndpoints => "Güncelleme adresi henüz ayarlanmamış.",
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => {
            "İndirilen dosya doğrulanamadı, bu yüzden kurulmadı."
        }
        Error::ReleaseNotFound => "Yayınlanmış bir sürüm bulunamadı.",
        _ => "Güncelleme yapılamadı. İnternet bağlantınızı denetleyip yeniden deneyin.",
    }
    .into()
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
    Ok(update.map(|u| UpdateInfo { version: u.version, notes: u.body }))
}

/// Returns only when something went wrong: on success the app exits and the installer restarts it.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<UpdateState>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Güncelleme zaten sürüyor.".into());
    }
    let res = run_install(&app, &state).await;
    state.busy.store(false, Ordering::SeqCst);
    res
}

async fn run_install(app: &AppHandle, state: &UpdateState) -> Result<(), String> {
    const RECORDING: &str = "Kayıt sürüyor. Kayıt bitince güncelleyebilirsiniz.";
    if app.state::<AppState>().snapshot().recording {
        return Err(RECORDING.into());
    }
    let update = state.found.lock().unwrap().as_ref().and_then(|(_, u)| u.clone());
    let update = update.ok_or("Yeni sürüm bulunamadı.")?;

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
            return Err(RECORDING.into());
        }
        let _ = app.emit("update-progress", 100);
        // Instant replay starts again by itself after the restart.
        let pipe = st.pipeline.lock().unwrap().take();
        if let Some(p) = pipe {
            p.shutdown();
        }
        update.install(bytes).map_err(message)
    })
    .await
    .map_err(|e| e.to_string())?
}
