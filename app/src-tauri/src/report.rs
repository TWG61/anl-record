//! "Report a problem": sends a report to the report server (`server/rapor`), which files it
//! in a private GitHub repository. The app keeps the number and key of each report it sent,
//! so only the sender sees its state and the answers, and can cancel it.
//!
//! Nothing goes over the network unless the user opens that page or sends a report.

use crate::AppState;
use anl_core::i18n::{self, tr, Text};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Manager;

/// Where the report server answers. Set after it is put on Cloudflare (server/rapor/README.md).
const SERVER: &str = "https://anl-record-rapor.anlrecord.workers.dev";

fn server() -> String {
    // Development builds can be pointed at a local copy (`wrangler dev`).
    if cfg!(debug_assertions) {
        if let Ok(s) = std::env::var("ANL_REPORT_SERVER") {
            return s.trim_end_matches('/').to_string();
        }
    }
    SERVER.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SentReport {
    pub id: u64,
    key: String,
    /// Seconds since 1970.
    pub sent_at: u64,
    /// The start of the message, to recognize it in the list.
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub at: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportState {
    /// "open", "closed" or "cancelled".
    pub status: String,
    pub replies: Vec<Reply>,
}

fn store_path(app: &tauri::AppHandle) -> PathBuf {
    app.state::<AppState>().settings_path.with_file_name("reports.json")
}

fn load(app: &tauri::AppHandle) -> Vec<SentReport> {
    std::fs::read_to_string(store_path(app)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(app: &tauri::AppHandle, list: &[SentReport]) -> Result<(), String> {
    let path = store_path(app);
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn client() -> Result<reqwest::Client, String> {
    // The same provider the updater installs; whichever runs first sets it up.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .user_agent(concat!("AnL-Record/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

/// The server's short error code, as a sentence for the user.
fn explain(status: reqwest::StatusCode, body: &str) -> String {
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_default();
    tr(match (status.as_u16(), code.as_str()) {
        (_, "too_short") => Text::ReportTooShort,
        (429, _) => Text::ReportTooMany,
        (404, _) => Text::ReportUnknown,
        _ => Text::ReportFailed,
    })
    .into()
}

fn offline(e: reqwest::Error) -> String {
    log::warn!("report server: {e}");
    tr(Text::ReportOffline).into()
}

async fn ask<T: for<'de> Deserialize<'de>>(req: reqwest::RequestBuilder) -> Result<T, String> {
    let res = req.send().await.map_err(offline)?;
    let status = res.status();
    let body = res.text().await.map_err(offline)?;
    if !status.is_success() {
        return Err(explain(status, &body));
    }
    serde_json::from_str(&body).map_err(|_| tr(Text::ReportFailed).to_string())
}

/// What is sent along with the message when the user leaves the box ticked. No names, paths
/// or other personal details.
fn system_summary(app: &tauri::AppHandle) -> String {
    let state = app.state::<AppState>();
    let s = state.settings.lock().unwrap().clone();
    let encoders: Vec<String> = anl_engine::available_encoders().iter().map(|e| crate::label(*e)).collect();
    let screens: Vec<String> = anl_engine::displays().iter().map(|d| format!("{}x{} ({})", d.width, d.height, d.gpu)).collect();
    [
        format!("OS: {}", crate::os::os_name()),
        format!("GPUs: {}", anl_engine::graphics_cards().join(", ")),
        format!("Screens: {}", screens.join(", ")),
        format!("Encoders: {}", encoders.join(", ")),
        format!(
            "Settings: {} FPS, {:?}, codec {:?}, device {:?}, replay {}",
            s.fps, s.profile, s.codec, s.encoder_device, s.replay.enabled
        ),
    ]
    .join("\n")
}

#[tauri::command]
pub async fn send_report(app: tauri::AppHandle, message: String, with_system: bool) -> Result<SentReport, String> {
    let message = message.trim().to_string();
    if message.chars().count() < 10 {
        return Err(tr(Text::ReportTooShort).into());
    }
    let lang = serde_json::to_value(i18n::lang()).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let system = if with_system { system_summary(&app) } else { String::new() };
    let body = serde_json::json!({
        "message": message,
        "version": env!("CARGO_PKG_VERSION"),
        "os": if cfg!(windows) { "windows" } else { "linux" },
        "lang": lang,
        "system": system,
    });
    #[derive(Deserialize)]
    struct Created {
        id: u64,
        key: String,
    }
    let c: Created = ask(client()?.post(format!("{}/reports", server())).json(&body)).await?;
    let sent = SentReport {
        id: c.id,
        key: c.key,
        sent_at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        excerpt: message.chars().take(80).collect(),
    };
    let mut list = load(&app);
    list.insert(0, sent.clone());
    list.truncate(50);
    if let Err(e) = save(&app, &list) {
        log::warn!("reports could not be saved: {e}");
    }
    Ok(sent)
}

/// Whether the report server is up: "online", "offline" (no internet) or "closed" (the address
/// answers, but not as the report server). Asked when the page opens.
#[tauri::command]
pub async fn report_server_state() -> String {
    let Ok(c) = client() else { return "offline".into() };
    match c.get(format!("{}/reports/0", server())).send().await {
        Err(_) => "offline".into(),
        Ok(res) => {
            let body = res.text().await.unwrap_or_default();
            // The server answers an unknown report with its own short error.
            if body.contains("\"error\":\"not_found\"") { "online".into() } else { "closed".into() }
        }
    }
}

/// The reports this computer sent, newest first (no network).
#[tauri::command]
pub fn my_reports(app: tauri::AppHandle) -> Vec<SentReport> {
    load(&app)
}

#[tauri::command]
pub async fn report_state(app: tauri::AppHandle, id: u64) -> Result<ReportState, String> {
    let r = load(&app).into_iter().find(|r| r.id == id).ok_or_else(|| tr(Text::ReportUnknown).to_string())?;
    // The key is base64url: safe in an address as it is.
    ask(client()?.get(format!("{}/reports/{id}?key={}", server(), r.key))).await
}

#[tauri::command]
pub async fn cancel_report(app: tauri::AppHandle, id: u64) -> Result<ReportState, String> {
    let r = load(&app).into_iter().find(|r| r.id == id).ok_or_else(|| tr(Text::ReportUnknown).to_string())?;
    #[derive(Deserialize)]
    struct Done {
        status: String,
    }
    let d: Done = ask(client()?.post(format!("{}/reports/{id}/cancel", server())).json(&serde_json::json!({ "key": r.key }))).await?;
    Ok(ReportState { status: d.status, replies: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a local copy of the server: ANL_REPORT_SERVER=http://127.0.0.1:8787 cargo test -- --ignored
    #[test]
    #[ignore]
    fn talks_to_the_report_server() {
        #[derive(Deserialize)]
        struct Created {
            id: u64,
            key: String,
        }
        let rt = tauri::async_runtime::block_on(async {
            let base = server();
            let c = client().unwrap();
            let short: Result<Created, _> = ask(c.post(format!("{base}/reports")).json(&serde_json::json!({"message": "kısa"}))).await;
            assert_eq!(short.err().as_deref(), Some(tr(Text::ReportTooShort)));
            let made: Created = ask(c.post(format!("{base}/reports")).json(&serde_json::json!({
                "message": "Rust istemcisinden deneme raporu", "version": "0.0.0", "os": "windows", "lang": "tr"
            })))
            .await
            .unwrap();
            let state: ReportState = ask(c.get(format!("{base}/reports/{}?key={}", made.id, made.key))).await.unwrap();
            assert_eq!(state.status, "open");
            let wrong: Result<ReportState, _> = ask(c.get(format!("{base}/reports/{}?key=nope", made.id))).await;
            assert_eq!(wrong.err().as_deref(), Some(tr(Text::ReportUnknown)));
            made.id
        });
        assert!(rt > 0);
    }

    #[test]
    fn offline_server_is_explained() {
        i18n::set_lang(i18n::Lang::En);
        let r: Result<ReportState, String> = tauri::async_runtime::block_on(async {
            ask(client().unwrap().get("http://127.0.0.1:9/reports/1?key=x")).await
        });
        assert_eq!(r.err().as_deref(), Some(tr(Text::ReportOffline)));
    }
    #[test]
    fn server_errors_read_as_sentences() {
        i18n::set_lang(i18n::Lang::En);
        let too_short = explain(reqwest::StatusCode::BAD_REQUEST, r#"{"error":"too_short"}"#);
        assert_eq!(too_short, tr(Text::ReportTooShort));
        assert_eq!(explain(reqwest::StatusCode::TOO_MANY_REQUESTS, "{}"), tr(Text::ReportTooMany));
        assert_eq!(explain(reqwest::StatusCode::BAD_GATEWAY, "nonsense"), tr(Text::ReportFailed));
    }
}
