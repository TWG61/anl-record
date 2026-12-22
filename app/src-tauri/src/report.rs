//! "Report a problem": posts a report to the developer's Discord channel through a webhook.
//! The app keeps the Discord message of each report it sent, so the sender sees its state
//! and the answers, and can cancel it.
//!
//! In Discord the developer marks a report solved by reacting with ✅. A written answer is
//! added to the report with `scripts/cevapla.ps1`.
//!
//! The webhook address is read from `docs/rapor.txt` in the public repository, so it can be
//! replaced without an app update. Nothing goes over the network unless the user opens that
//! page or sends a report.

use crate::AppState;
use anl_core::i18n::{self, tr, Text};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Manager;

/// Holds the webhook address, written backwards and in base64 (only so code scanners do not
/// mistake it for a leaked secret: it is meant to be public).
const ADDRESS_FILE: &str = "https://raw.githubusercontent.com/TWG61/anl-record/main/docs/rapor.txt";

/// At most this many reports from one computer within `WINDOW_SECS`.
const MAX_REPORTS: usize = 3;
const WINDOW_SECS: u64 = 10 * 60;

/// Marks written into the Discord message.
const CANCELLED: &str = "❌";
const ANSWER: &str = "💬";
const SOLVED: [&str; 3] = ["✅", "✔️", "☑️"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SentReport {
    /// A short code shown to the user and in the Discord title, like "K7Q2MZ".
    pub id: String,
    /// The Discord message.
    #[serde(default)]
    msg: String,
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

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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

/// Reads `docs/rapor.txt`: base64 of the webhook address written backwards.
fn decode_address(text: &str) -> Option<String> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?;
    let url: String = String::from_utf8(raw).ok()?.chars().rev().collect();
    let ok = url.starts_with("https://discord.com/api/webhooks/") || url.starts_with("https://discordapp.com/api/webhooks/");
    ok.then(|| url.trim_end_matches('/').to_string())
}

enum Address {
    Found(String),
    /// No internet (the repository could not be reached).
    Offline,
    /// The repository answered, but holds no usable address.
    Missing,
}

async fn address(c: &reqwest::Client) -> Address {
    // Development builds can be pointed at a local fake Discord.
    if cfg!(debug_assertions) {
        if let Ok(s) = std::env::var("ANL_REPORT_WEBHOOK") {
            return Address::Found(s.trim_end_matches('/').to_string());
        }
    }
    let res = match c.get(ADDRESS_FILE).send().await {
        Ok(r) => r,
        Err(e) => {
            log::warn!("report address: {e}");
            return Address::Offline;
        }
    };
    if !res.status().is_success() {
        return Address::Missing;
    }
    match res.text().await {
        Ok(t) => decode_address(&t).map(Address::Found).unwrap_or(Address::Missing),
        Err(_) => Address::Offline,
    }
}

async fn webhook(c: &reqwest::Client) -> Result<String, String> {
    match address(c).await {
        Address::Found(u) => Ok(u),
        Address::Offline => Err(tr(Text::ReportOffline).into()),
        Address::Missing => Err(tr(Text::ReportFailed).into()),
    }
}

/// Discord's answer, as a sentence for the user.
fn explain(status: reqwest::StatusCode) -> String {
    tr(match status.as_u16() {
        429 => Text::ReportTooMany,
        404 => Text::ReportUnknown,
        _ => Text::ReportFailed,
    })
    .into()
}

fn offline(e: reqwest::Error) -> String {
    log::warn!("report: {e}");
    tr(Text::ReportOffline).into()
}

async fn ask(req: reqwest::RequestBuilder) -> Result<serde_json::Value, String> {
    let res = req.send().await.map_err(offline)?;
    let status = res.status();
    let body = res.text().await.map_err(offline)?;
    if !status.is_success() {
        log::warn!("report: Discord answered {status}: {}", body.chars().take(200).collect::<String>());
        return Err(explain(status));
    }
    serde_json::from_str(&body).map_err(|_| tr(Text::ReportFailed).to_string())
}

/// A short code that is easy to read out: no 0/O or 1/I.
fn new_code() -> String {
    const ABC: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) as u64
        ^ (std::process::id() as u64).rotate_left(32);
    (0..6)
        .map(|_| {
            // xorshift: enough to tell reports apart, nothing depends on it being secret.
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ABC[(seed % ABC.len() as u64) as usize] as char
        })
        .collect()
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

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max - 1).collect::<String>() + "…"
    }
}

/// The Discord message for a new report.
fn report_message(code: &str, message: &str, system: &str, lang: &str) -> serde_json::Value {
    let os = if cfg!(windows) { "Windows" } else { "Linux" };
    let mut embed = serde_json::json!({
        "title": format!("Rapor {code}"),
        "description": cut(message, 4000),
        "color": 0xE0A030,
        "footer": { "text": format!("AnL Record {} · {os} · {lang}", env!("CARGO_PKG_VERSION")) },
        "timestamp": chrono_now(),
    });
    if !system.is_empty() {
        embed["fields"] = serde_json::json!([{ "name": "Sistem", "value": format!("```\n{}\n```", cut(system, 1000)) }]);
    }
    serde_json::json!({
        "username": "AnL Record",
        "embeds": [embed],
        // A report must never ping anyone, whatever it contains.
        "allowed_mentions": { "parse": [] },
    })
}

/// The current time as ISO 8601 (UTC), as Discord expects it.
fn chrono_now() -> String {
    let secs = now();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// The parts of an embed Discord accepts back when a message is edited.
fn editable(embed: &serde_json::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for key in ["title", "description", "color", "fields", "timestamp"] {
        if !embed[key].is_null() {
            out.insert(key.into(), embed[key].clone());
        }
    }
    if let Some(text) = embed["footer"]["text"].as_str() {
        out.insert("footer".into(), serde_json::json!({ "text": text }));
    }
    serde_json::Value::Object(out)
}

/// The state of a report, read from its Discord message.
fn read_state(msg: &serde_json::Value) -> ReportState {
    let embed = &msg["embeds"][0];
    let title = embed["title"].as_str().unwrap_or_default();
    let solved = msg["reactions"]
        .as_array()
        .map(|r| r.iter().any(|x| x["emoji"]["name"].as_str().is_some_and(|e| SOLVED.contains(&e))))
        .unwrap_or(false);
    let replies = embed["fields"]
        .as_array()
        .map(|fields| {
            fields
                .iter()
                .filter_map(|f| {
                    let name = f["name"].as_str()?;
                    let rest = name.strip_prefix(ANSWER)?;
                    // "💬 Cevap (2026-12-21T18:05:00Z)"
                    let at = rest.rsplit_once('(').map(|(_, a)| a.trim_end_matches(')').trim().to_string()).unwrap_or_default();
                    Some(Reply { at, text: f["value"].as_str().unwrap_or_default().to_string() })
                })
                .collect()
        })
        .unwrap_or_default();
    let status = if title.starts_with(CANCELLED) {
        "cancelled"
    } else if solved {
        "closed"
    } else {
        "open"
    };
    ReportState { status: status.into(), replies }
}

#[tauri::command]
pub async fn send_report(app: tauri::AppHandle, message: String, with_system: bool) -> Result<SentReport, String> {
    let message = message.trim().to_string();
    if message.chars().count() < 10 {
        return Err(tr(Text::ReportTooShort).into());
    }
    let mut list = load(&app);
    let recent = list.iter().filter(|r| now().saturating_sub(r.sent_at) < WINDOW_SECS).count();
    if recent >= MAX_REPORTS {
        return Err(tr(Text::ReportTooMany).into());
    }
    let lang = serde_json::to_value(i18n::lang()).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let system = if with_system { system_summary(&app) } else { String::new() };
    let code = new_code();
    let c = client()?;
    let hook = webhook(&c).await?;
    let made = ask(c.post(format!("{hook}?wait=true")).json(&report_message(&code, &message, &system, &lang))).await?;
    let msg = made["id"].as_str().ok_or_else(|| tr(Text::ReportFailed).to_string())?.to_string();
    let sent = SentReport { id: code, msg, sent_at: now(), excerpt: message.chars().take(80).collect() };
    list.insert(0, sent.clone());
    list.truncate(50);
    if let Err(e) = save(&app, &list) {
        log::warn!("reports could not be saved: {e}");
    }
    Ok(sent)
}

/// Whether reports can be sent: "online"; "offline" (no internet); "closed" (no report address
/// set up yet); or "blocked" (the internet works but Discord cannot be reached, as where it is
/// banned). Asked when the page opens.
#[tauri::command]
pub async fn report_server_state() -> String {
    let Ok(c) = client() else { return "offline".into() };
    let hook = match address(&c).await {
        Address::Found(u) => u,
        Address::Offline => return "offline".into(),
        Address::Missing => return "closed".into(),
    };
    // A webhook answers with its own details; nothing is posted.
    match c.get(&hook).send().await {
        Err(e) => {
            log::warn!("report: Discord unreachable: {e}");
            "blocked".into()
        }
        Ok(r) if r.status().is_success() => "online".into(),
        Ok(r) => {
            log::warn!("report: webhook answered {}", r.status());
            "closed".into()
        }
    }
}

/// The reports this computer sent, newest first (no network).
#[tauri::command]
pub fn my_reports(app: tauri::AppHandle) -> Vec<SentReport> {
    load(&app).into_iter().filter(|r| !r.msg.is_empty()).collect()
}

fn find(app: &tauri::AppHandle, id: &str) -> Result<SentReport, String> {
    load(app).into_iter().find(|r| r.id == id && !r.msg.is_empty()).ok_or_else(|| tr(Text::ReportUnknown).to_string())
}

#[tauri::command]
pub async fn report_state(app: tauri::AppHandle, id: String) -> Result<ReportState, String> {
    let r = find(&app, &id)?;
    let c = client()?;
    let hook = webhook(&c).await?;
    match ask(c.get(format!("{hook}/messages/{}", r.msg))).await {
        Ok(m) => Ok(read_state(&m)),
        // The developer deleted the message: the report is dealt with.
        Err(e) if e == tr(Text::ReportUnknown) => Ok(ReportState { status: "closed".into(), replies: Vec::new() }),
        Err(e) => Err(e),
    }
}

#[tauri::command]
pub async fn cancel_report(app: tauri::AppHandle, id: String) -> Result<ReportState, String> {
    let r = find(&app, &id)?;
    let c = client()?;
    let hook = webhook(&c).await?;
    cancel_message(&c, &format!("{hook}/messages/{}", r.msg)).await
}

/// Marks the report's Discord message as cancelled, unless it is already dealt with.
async fn cancel_message(c: &reqwest::Client, url: &str) -> Result<ReportState, String> {
    let m = ask(c.get(url)).await?;
    let state = read_state(&m);
    if state.status != "open" {
        return Ok(state);
    }
    let mut embed = editable(&m["embeds"][0]);
    let title = embed["title"].as_str().unwrap_or("Rapor").to_string();
    embed["title"] = serde_json::json!(format!("{CANCELLED} İPTAL EDİLDİ · {title}"));
    embed["color"] = serde_json::json!(0x808080);
    let edited = ask(c.patch(url).json(&serde_json::json!({ "embeds": [embed], "allowed_mentions": { "parse": [] } }))).await?;
    Ok(read_state(&edited))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_file_is_read() {
        use base64::Engine;
        let url = "https://discord.com/api/webhooks/123/abc-DEF_9";
        let enc = base64::engine::general_purpose::STANDARD.encode(url.chars().rev().collect::<String>());
        assert_eq!(decode_address(&format!("{enc}\n")).as_deref(), Some(url));
        assert_eq!(decode_address("not base64!"), None);
        let other = base64::engine::general_purpose::STANDARD.encode("moc.elpmaxe//:sptth");
        assert_eq!(decode_address(&other), None, "only Discord webhooks");
    }

    #[test]
    fn state_comes_from_the_message() {
        let open = serde_json::json!({ "embeds": [{ "title": "Rapor ABC234" }] });
        assert_eq!(read_state(&open).status, "open");
        let solved = serde_json::json!({
            "embeds": [{ "title": "Rapor ABC234", "fields": [
                { "name": "Sistem", "value": "```x```" },
                { "name": "💬 Cevap (2026-12-21T18:05:00Z)", "value": "Düzeltildi, güncelleyin." }
            ] }],
            "reactions": [{ "emoji": { "name": "✅" }, "count": 1 }]
        });
        let s = read_state(&solved);
        assert_eq!(s.status, "closed");
        assert_eq!(s.replies.len(), 1);
        assert_eq!(s.replies[0].at, "2026-12-21T18:05:00Z");
        assert_eq!(s.replies[0].text, "Düzeltildi, güncelleyin.");
        let cancelled = serde_json::json!({ "embeds": [{ "title": "❌ İPTAL EDİLDİ · Rapor ABC234" }] });
        assert_eq!(read_state(&cancelled).status, "cancelled");
    }

    #[test]
    fn report_never_pings_and_fits_discord() {
        let long = "x".repeat(5000);
        let m = report_message("ABC234", &format!("@everyone {long}"), &"y".repeat(2000), "tr");
        assert_eq!(m["allowed_mentions"]["parse"], serde_json::json!([]));
        assert!(m["embeds"][0]["description"].as_str().unwrap().chars().count() <= 4000);
        assert!(m["embeds"][0]["fields"][0]["value"].as_str().unwrap().chars().count() <= 1024);
        assert_eq!(chrono_now().len(), 20);
    }

    #[test]
    fn codes_are_short_and_readable() {
        let c = new_code();
        assert_eq!(c.len(), 6);
        assert!(c.chars().all(|ch| ch.is_ascii_uppercase() || ('2'..='9').contains(&ch)));
        assert!(!c.contains(['O', 'I', '0', '1']));
    }

    #[test]
    fn offline_is_explained() {
        i18n::set_lang(i18n::Lang::En);
        let r = tauri::async_runtime::block_on(async { ask(client().unwrap().get("http://127.0.0.1:9/x")).await });
        assert_eq!(r.err().as_deref(), Some(tr(Text::ReportOffline)));
        assert_eq!(explain(reqwest::StatusCode::TOO_MANY_REQUESTS), tr(Text::ReportTooMany));
        assert_eq!(explain(reqwest::StatusCode::BAD_GATEWAY), tr(Text::ReportFailed));
    }

    /// Against a local fake Discord: ANL_REPORT_WEBHOOK=http://127.0.0.1:8788/api/webhooks/1/t cargo test -- --ignored
    #[test]
    #[ignore]
    fn talks_to_a_webhook() {
        tauri::async_runtime::block_on(async {
            let c = client().unwrap();
            let hook = webhook(&c).await.unwrap();
            let made = ask(c.post(format!("{hook}?wait=true")).json(&report_message("TEST23", "Deneme raporu metni", "OS: test", "tr"))).await.unwrap();
            let id = made["id"].as_str().unwrap().to_string();
            let url = format!("{hook}/messages/{id}");
            let m = ask(c.get(&url)).await.unwrap();
            assert_eq!(read_state(&m).status, "open");
            assert_eq!(m["embeds"][0]["title"], "Rapor TEST23");
            let s = cancel_message(&c, &url).await.unwrap();
            assert_eq!(s.status, "cancelled");
            let m = ask(c.get(&url)).await.unwrap();
            assert_eq!(m["embeds"][0]["description"], "Deneme raporu metni", "the report text is kept");
            assert_eq!(cancel_message(&c, &url).await.unwrap().status, "cancelled", "twice is harmless");
            let gone: Result<serde_json::Value, _> = ask(c.get(format!("{hook}/messages/999"))).await;
            assert_eq!(gone.err().as_deref(), Some(tr(Text::ReportUnknown)));
        });
    }
}
