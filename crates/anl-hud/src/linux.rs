//! Linux: the desktop's own notifications (`org.freedesktop.Notifications` over D-Bus), and
//! the chime played by the sound server's player program.

use crate::{chime_wav, NotifyKind};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use zbus::Variant;

enum Msg {
    Show { title: String, body: String },
    Quit,
}

pub struct Notifier {
    tx: Sender<Msg>,
    enabled: Arc<AtomicBool>,
    sound_enabled: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Notifier {
    pub fn start(enabled: bool, sound_enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let join = std::thread::Builder::new()
            .name("anl-notifier".into())
            .spawn(move || {
                let mut conn: Option<zbus::Connection> = None;
                // Each notification replaces the last one instead of piling up.
                let mut last_id = 0u32;
                for msg in rx {
                    let Msg::Show { title, body } = msg else { break };
                    if conn.is_none() {
                        conn = futures_lite::future::block_on(zbus::Connection::session())
                            .map_err(|e| log::warn!("notifications unavailable: {e}"))
                            .ok();
                    }
                    let Some(c) = &conn else { continue };
                    match futures_lite::future::block_on(show(c, last_id, &title, &body)) {
                        Ok(id) => last_id = id,
                        Err(e) => {
                            log::warn!("notification not shown: {e}");
                            conn = None;
                            last_id = 0;
                        }
                    }
                }
            })
            .ok();
        Self {
            tx,
            enabled: Arc::new(AtomicBool::new(enabled)),
            sound_enabled: Arc::new(AtomicBool::new(sound_enabled)),
            join,
        }
    }

    pub fn configure(&self, show_notifications: bool, play_sounds: bool) {
        self.enabled.store(show_notifications, Ordering::Relaxed);
        self.sound_enabled.store(play_sounds, Ordering::Relaxed);
    }

    /// Shows a short notification (gone after 2.4 s) and plays a soft cue if enabled.
    pub fn notify(&self, kind: NotifyKind, title: impl Into<String>, subtitle: impl Into<String>) {
        if self.sound_enabled.load(Ordering::Relaxed) {
            play_chime(kind);
        }
        if self.enabled.load(Ordering::Relaxed) {
            let _ = self.tx.send(Msg::Show { title: title.into(), body: subtitle.into() });
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// How long a notification stays: longer texts need more time to read.
fn timeout_ms(body: &str) -> i32 {
    if body.chars().count() > 48 {
        5000
    } else {
        2400
    }
}

async fn show(c: &zbus::Connection, replaces: u32, title: &str, body: &str) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Variant> = HashMap::new();
    hints.insert("urgency", Variant::U8(1));
    // Not kept in the notification list, and silent (we play our own soft cue, if wanted).
    hints.insert("transient", Variant::Bool(true));
    hints.insert("suppress-sound", Variant::Bool(true));
    // The installed anl-record.desktop (its icon and name show with the notification).
    hints.insert("desktop-entry", Variant::from("anl-record"));
    let actions: Vec<&str> = Vec::new();
    let reply = c
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &("AnL Record", replaces, "anl-record", title, body, actions, hints, timeout_ms(body)),
        )
        .await?;
    reply.body().deserialize::<u32>()
}

fn play_chime(kind: NotifyKind) {
    let Some(wav) = chime_wav(kind) else { return };
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("anl-record-{}.wav", format!("{kind:?}").to_lowercase()));
    let written = std::fs::metadata(&path).is_ok_and(|m| m.len() as usize == wav.len());
    if !written && std::fs::write(&path, &wav).is_err() {
        return;
    }
    std::thread::spawn(move || {
        for player in [&["pw-play"][..], &["paplay"], &["aplay", "-q"]] {
            let status = Command::new(player[0])
                .args(&player[1..])
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match status {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_stay_longer() {
        assert_eq!(timeout_ms("Saved"), 2400);
        assert_eq!(timeout_ms(&"x".repeat(80)), 5000);
    }
}
