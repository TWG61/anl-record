//! Linux hotkeys.
//!
//! X11, and X11 programs on Wayland (which most games are): the keys are taken from the X
//! server by their physical position, the way the settings page records them.
//! Wayland: the desktop's global shortcuts (xdg-desktop-portal `GlobalShortcuts`); the
//! desktop asks the user once to confirm them.

use crate::HotkeyAction;
use anl_core::i18n::{fill, tr, Text};
use anl_core::HotkeyConfig;
use futures_lite::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, ModMask, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

/// A key by its place on the keyboard (Linux input code) and its name for the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    code: u16,
    /// The ISO key next to left Shift is recorded with the same name as backslash.
    alt_code: Option<u16>,
    xkb: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Binding {
    action: HotkeyAction,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    key: Key,
}

impl Binding {
    fn has_mods(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }

    /// The trigger in the desktop's notation, e.g. `CTRL+SHIFT+m`.
    fn trigger(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "CTRL+"), (self.alt, "ALT+"), (self.shift, "SHIFT+"), (self.win, "LOGO+")] {
            if on {
                s.push_str(name);
            }
        }
        s + &self.key.xkb
    }
}

const LETTERS: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LETTER_CODES: [u16; 26] =
    [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];

fn key(code: u16, xkb: &str) -> Key {
    Key { code, alt_code: None, xkb: xkb.into() }
}

/// A key name as the settings page writes it (`F9`, `M`, `Numpad0`, `\`, `VK186`).
fn parse_key(up: &str) -> Option<Key> {
    if let Some(n) = up.strip_prefix('F').and_then(|r| r.parse::<u16>().ok()) {
        let code = match n {
            1..=10 => 58 + n,
            11 => 87,
            12 => 88,
            13..=24 => 170 + n,
            _ => return None,
        };
        return Some(key(code, &format!("F{n}")));
    }
    if let Some(rest) = up.strip_prefix("VK") {
        if let Ok(vk) = rest.parse::<u32>() {
            return vk_key(vk);
        }
    }
    if let Some(rest) = up.strip_prefix("NUMPAD").or_else(|| up.strip_prefix("NUM")) {
        const DIGITS: [u16; 10] = [82, 79, 80, 81, 75, 76, 77, 71, 72, 73];
        if let Ok(n) = rest.parse::<usize>() {
            return DIGITS.get(n).map(|c| key(*c, &format!("KP_{n}")));
        }
        return match rest {
            "MULTIPLY" | "*" => Some(key(55, "KP_Multiply")),
            "ADD" | "+" => Some(key(78, "KP_Add")),
            "SUBTRACT" | "-" => Some(key(74, "KP_Subtract")),
            "DECIMAL" | "." => Some(key(83, "KP_Decimal")),
            "DIVIDE" | "/" => Some(key(98, "KP_Divide")),
            "ENTER" => Some(key(96, "KP_Enter")),
            _ => None,
        };
    }
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if let Some(i) = LETTERS.iter().position(|l| *l == b) {
            return Some(key(LETTER_CODES[i], &(b.to_ascii_lowercase() as char).to_string()));
        }
        if b.is_ascii_digit() {
            let code = if b == b'0' { 11 } else { (b - b'1') as u16 + 2 };
            return Some(key(code, &(b as char).to_string()));
        }
    }
    let (code, xkb) = match up {
        "SPACE" => (57, "space"),
        "TAB" => (15, "Tab"),
        "ESC" | "ESCAPE" => (1, "Escape"),
        "INSERT" | "INS" => (110, "Insert"),
        "DELETE" | "DEL" => (111, "Delete"),
        "HOME" => (102, "Home"),
        "END" => (107, "End"),
        "PAGEUP" | "PGUP" => (104, "Prior"),
        "PAGEDOWN" | "PGDN" => (109, "Next"),
        "PRINTSCREEN" | "PRTSC" => (99, "Print"),
        "SCROLLLOCK" => (70, "Scroll_Lock"),
        "PAUSE" => (119, "Pause"),
        "BACKSPACE" => (14, "BackSpace"),
        "UP" | "ARROWUP" => (103, "Up"),
        "DOWN" | "ARROWDOWN" => (108, "Down"),
        "LEFT" | "ARROWLEFT" => (105, "Left"),
        "RIGHT" | "ARROWRIGHT" => (106, "Right"),
        "MINUS" | "-" => (12, "minus"),
        "EQUAL" | "=" => (13, "equal"),
        "BRACKETLEFT" | "[" => (26, "bracketleft"),
        "BRACKETRIGHT" | "]" => (27, "bracketright"),
        "SEMICOLON" | ";" => (39, "semicolon"),
        "QUOTE" | "'" => (40, "apostrophe"),
        "COMMA" | "," => (51, "comma"),
        "PERIOD" | "." => (52, "period"),
        "SLASH" | "/" => (53, "slash"),
        "BACKSLASH" | "\\" => return Some(Key { code: 43, alt_code: Some(86), xkb: "backslash".into() }),
        "INTLBACKSLASH" | "<" | ">" => return Some(Key { code: 86, alt_code: Some(43), xkb: "less".into() }),
        "BACKQUOTE" | "`" => (41, "grave"),
        _ => return None,
    };
    Some(key(code, xkb))
}

/// Windows key numbers, which the settings page falls back to for unusual keys.
fn vk_key(vk: u32) -> Option<Key> {
    let name = match vk {
        48..=57 | 65..=90 => (vk as u8 as char).to_string(),
        112..=135 => format!("F{}", vk - 111),
        96..=105 => format!("NUMPAD{}", vk - 96),
        186 => ";".into(),
        187 => "=".into(),
        188 => ",".into(),
        189 => "-".into(),
        190 => ".".into(),
        191 => "/".into(),
        192 => "`".into(),
        219 => "[".into(),
        220 => "\\".into(),
        221 => "]".into(),
        222 => "'".into(),
        226 => "<".into(),
        _ => return None,
    };
    parse_key(&name)
}

/// Parse a hotkey like `"F9"`, `"Ctrl+Shift+M"`, `"Alt+F10"`, `"Numpad0"`.
fn parse_hotkey(spec: &str) -> Option<(bool, bool, bool, bool, Key)> {
    let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
    let mut k = None;
    // "Ctrl++" style specs are not produced by the settings page; a lone "+" is not a key.
    for part in spec.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        let up = part.to_ascii_uppercase();
        match up.as_str() {
            "CTRL" | "CONTROL" => ctrl = true,
            "ALT" => alt = true,
            "SHIFT" => shift = true,
            "WIN" | "SUPER" | "META" => win = true,
            _ => k = parse_key(&up),
        }
    }
    k.map(|k| (ctrl, alt, shift, win, k))
}

fn label(action: HotkeyAction) -> Text {
    match action {
        HotkeyAction::ToggleRecord => Text::MenuRecord,
        HotkeyAction::TogglePause => Text::MenuPause,
        HotkeyAction::SaveClip => Text::MenuClip,
        HotkeyAction::ToggleMuteMic => Text::MenuMic,
    }
}

fn compile_bindings(cfg: &HotkeyConfig) -> (Vec<Binding>, Vec<String>) {
    let mut out: Vec<Binding> = Vec::new();
    let mut warnings = Vec::new();
    let entries = [
        (HotkeyAction::ToggleRecord, cfg.record.as_str()),
        (HotkeyAction::TogglePause, cfg.pause.as_str()),
        (HotkeyAction::SaveClip, cfg.save_clip.as_str()),
        (HotkeyAction::ToggleMuteMic, cfg.mute_mic.as_str()),
    ];
    for (action, spec) in entries {
        let s = spec.trim();
        if s.is_empty() {
            continue;
        }
        match parse_hotkey(s) {
            Some((ctrl, alt, shift, win, key)) => {
                let b = Binding { action, ctrl, alt, shift, win, key };
                if out.iter().any(|o| o.key.code == b.key.code && o.trigger() == b.trigger()) {
                    warnings.push(fill(Text::KeyConflict, &[&tr(label(action)), &s]));
                }
                log::info!("hotkey bound: {action:?} -> '{s}' (key {}, {})", b.key.code, b.trigger());
                out.push(b);
            }
            None => warnings.push(fill(Text::KeyInvalid, &[&tr(label(action)), &s])),
        }
    }
    (out, warnings)
}

struct Shared {
    bindings: Mutex<Vec<Binding>>,
    suspended: AtomicBool,
    last_fired: Mutex<[Option<Instant>; 5]>,
    tx: Mutex<Sender<HotkeyAction>>,
}

impl Shared {
    /// Sends the action unless it fired less than 200 ms ago (one press seen two ways).
    fn fire(&self, action: HotkeyAction) {
        if self.suspended.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        let mut last = self.last_fired.lock().unwrap();
        let slot = &mut last[action as usize];
        if slot.is_some_and(|t| now.duration_since(t) < Duration::from_millis(200)) {
            return;
        }
        *slot = Some(now);
        let _ = self.tx.lock().unwrap().send(action);
    }

    /// The binding a key press means: an exact modifier match first, then a bare key (which
    /// also fires while Shift or Ctrl is held, as in games for sprinting or crouching).
    fn find(&self, code: u16, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<HotkeyAction> {
        let binds = self.bindings.lock().unwrap();
        let hit = |b: &&Binding| b.key.code == code || b.key.alt_code == Some(code);
        binds
            .iter()
            .filter(hit)
            .find(|b| b.has_mods() && b.ctrl == ctrl && b.alt == alt && b.shift == shift && b.win == win)
            .or_else(|| binds.iter().filter(hit).find(|b| !b.has_mods() && !alt && !win))
            .map(|b| b.action)
    }
}

// ─────────────────────────── X11 ───────────────────────────

const SHIFT: u16 = 1;
const LOCK: u16 = 2;
const CONTROL: u16 = 4;
const MOD1: u16 = 8;
const MOD2: u16 = 16;
const MOD4: u16 = 64;
/// Caps Lock and Num Lock must not stop a hotkey.
const IGNORED: [u16; 4] = [0, LOCK, MOD2, LOCK | MOD2];
/// X key numbers are the Linux input codes plus 8.
const X_OFFSET: u16 = 8;

fn mask(b: &Binding) -> u16 {
    let mut m = 0;
    if b.shift {
        m |= SHIFT;
    }
    if b.ctrl {
        m |= CONTROL;
    }
    if b.alt {
        m |= MOD1;
    }
    if b.win {
        m |= MOD4;
    }
    m
}

/// Every (X key number, modifier state) to take from the X server.
fn grab_list(binds: &[Binding]) -> Vec<(u8, u16)> {
    let mut out = Vec::new();
    for b in binds {
        let bases: Vec<u16> = if b.has_mods() {
            vec![mask(b)]
        } else {
            [0, SHIFT, CONTROL, SHIFT | CONTROL]
                .into_iter()
                .filter(|m| !binds.iter().any(|o| o.has_mods() && o.key.code == b.key.code && mask(o) == *m))
                .collect()
        };
        for code in std::iter::once(b.key.code).chain(b.key.alt_code) {
            let Ok(kc) = u8::try_from(code + X_OFFSET) else { continue };
            for base in &bases {
                for ig in IGNORED {
                    out.push((kc, base | ig));
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

struct X11 {
    conn: Arc<RustConnection>,
    root: Window,
    wake: Window,
    grabbed: Mutex<Vec<(u8, u16)>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl X11 {
    fn start(shared: Arc<Shared>) -> Option<Self> {
        std::env::var_os("DISPLAY")?;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let wake = conn.generate_id().ok()?;
        conn.create_window(0, wake, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())
            .ok()?
            .check()
            .ok()?;
        let conn = Arc::new(conn);
        let stop = Arc::new(AtomicBool::new(false));
        let (c, s) = (conn.clone(), stop.clone());
        let join = std::thread::Builder::new()
            .name("anl-hotkey-x11".into())
            .spawn(move || x11_loop(&c, &shared, &s))
            .ok()?;
        Some(Self { conn, root, wake, grabbed: Mutex::new(Vec::new()), stop, join: Some(join) })
    }

    /// Takes the keys of `binds` (none while suspended). Returns how many could be taken.
    fn regrab(&self, binds: &[Binding], suspended: bool) -> usize {
        let mut grabbed = self.grabbed.lock().unwrap();
        for (kc, m) in grabbed.drain(..) {
            let _ = self.conn.ungrab_key(kc, self.root, ModMask::from(m));
        }
        let mut taken = 0;
        if !suspended {
            for (kc, m) in grab_list(binds) {
                let ok = self
                    .conn
                    .grab_key(true, self.root, ModMask::from(m), kc, GrabMode::ASYNC, GrabMode::ASYNC)
                    .is_ok_and(|c| c.check().is_ok());
                if ok {
                    grabbed.push((kc, m));
                    taken += 1;
                } else if m & (LOCK | MOD2) == 0 {
                    log::warn!("hotkey key {kc} (modifiers {m}) is taken by another program");
                }
            }
        }
        let _ = self.conn.flush();
        taken
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        self.regrab(&[], true);
        self.stop.store(true, Ordering::SeqCst);
        let wake = ClientMessageEvent::new(32, self.wake, x11rb::NONE, [0u32; 5]);
        let _ = self.conn.send_event(false, self.wake, EventMask::NO_EVENT, wake);
        let _ = self.conn.flush();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        let _ = self.conn.destroy_window(self.wake);
        let _ = self.conn.flush();
    }
}

fn x11_loop(conn: &RustConnection, shared: &Shared, stop: &AtomicBool) {
    let mut down: HashSet<u8> = HashSet::new();
    let mut released: HashMap<u8, u32> = HashMap::new();
    while let Ok(ev) = conn.wait_for_event() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match ev {
            Event::KeyPress(e) => {
                // Held keys repeat: either as more presses, or as release+press with one timestamp.
                let repeat = !down.insert(e.detail) || released.get(&e.detail).is_some_and(|t| e.time.wrapping_sub(*t) <= 1);
                if repeat {
                    continue;
                }
                let st = u16::from(e.state);
                let code = (e.detail as u16).saturating_sub(X_OFFSET);
                if let Some(a) = shared.find(code, st & CONTROL != 0, st & MOD1 != 0, st & SHIFT != 0, st & MOD4 != 0) {
                    shared.fire(a);
                }
            }
            Event::KeyRelease(e) => {
                down.remove(&e.detail);
                released.insert(e.detail, e.time);
            }
            _ => {}
        }
    }
}

// ─────────────────────────── Wayland ───────────────────────────

struct Portal {
    stop: async_channel::Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl Portal {
    /// Starts the desktop's global shortcuts. Waits briefly to learn whether the desktop has them.
    fn start(shared: Arc<Shared>, binds: Vec<Binding>) -> Option<Self> {
        let (stop, stop_rx) = async_channel::bounded(1);
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("anl-hotkey-portal".into())
            .spawn(move || {
                let r = futures_lite::future::block_on(portal_loop(&shared, &binds, stop_rx, &ready_tx));
                if let Err(e) = r {
                    log::warn!("desktop shortcuts unavailable: {e}");
                    let _ = ready_tx.send(false);
                }
            })
            .ok()?;
        let me = Self { stop, join: Some(join) };
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) | Err(mpsc::RecvTimeoutError::Timeout) => Some(me),
            _ => None,
        }
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        self.stop.close();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

async fn portal_loop(
    shared: &Shared,
    binds: &[Binding],
    stop: async_channel::Receiver<()>,
    ready: &Sender<bool>,
) -> Result<(), ashpd::Error> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    // Lets the desktop name the app in its dialog (newer portals; harmless elsewhere).
    if let Ok(id) = ashpd::AppID::try_from("app.anlrecord.desktop") {
        let _ = ashpd::register_host_app(id).await;
    }
    let proxy = GlobalShortcuts::new().await?;
    let _ = ready.send(true);
    let session = proxy.create_session(Default::default()).await?;
    let shortcuts: Vec<NewShortcut> = binds
        .iter()
        .map(|b| {
            let trigger = b.trigger();
            NewShortcut::new(b.action.id(), tr(label(b.action))).preferred_trigger(Some(trigger.as_str()))
        })
        .collect();
    let mut activated = proxy.receive_activated().await?;
    let bound = proxy.bind_shortcuts(&session, &shortcuts, None, Default::default()).await?.response()?;
    for s in bound.shortcuts() {
        log::info!("desktop shortcut {}: {}", s.id(), s.trigger_description());
    }
    loop {
        let next = futures_lite::future::or(async { Some(activated.next().await) }, async {
            let _ = stop.recv().await;
            None
        })
        .await;
        match next {
            Some(Some(a)) => {
                if let Some(action) = HotkeyAction::ALL.into_iter().find(|x| x.id() == a.shortcut_id()) {
                    shared.fire(action);
                }
            }
            _ => break,
        }
    }
    let _ = session.close().await;
    Ok(())
}

fn wayland_session() -> bool {
    let kind = std::env::var("XDG_SESSION_TYPE").unwrap_or_default().to_ascii_lowercase();
    kind == "wayland" || (kind != "x11" && std::env::var_os("WAYLAND_DISPLAY").is_some())
}

// ─────────────────────────── Manager ───────────────────────────

pub struct HotkeyManager {
    shared: Arc<Shared>,
    x11: Option<X11>,
    portal: Mutex<Option<Portal>>,
    wayland: bool,
}

impl HotkeyManager {
    pub fn start<F>(initial: HotkeyConfig, on_action: F) -> (Self, Vec<String>)
    where
        F: Fn(HotkeyAction) + Send + 'static,
    {
        let (bindings, mut warnings) = compile_bindings(&initial);
        let (tx, rx) = mpsc::channel::<HotkeyAction>();
        std::thread::Builder::new()
            .name("anl-hotkey-dispatch".into())
            .spawn(move || {
                for act in rx {
                    log::info!("global hotkey fired: {act:?}");
                    on_action(act);
                }
            })
            .ok();
        let shared = Arc::new(Shared {
            bindings: Mutex::new(bindings.clone()),
            suspended: AtomicBool::new(false),
            last_fired: Mutex::new([None; 5]),
            tx: Mutex::new(tx),
        });
        let wayland = wayland_session();
        // On Wayland this still catches the keys inside X11 games (most games are).
        let x11 = X11::start(shared.clone());
        if let Some(x) = &x11 {
            x.regrab(&bindings, false);
        }
        let portal = if wayland && !bindings.is_empty() { Portal::start(shared.clone(), bindings.clone()) } else { None };
        if (wayland && portal.is_none() && !bindings.is_empty()) || (!wayland && x11.is_none()) {
            warnings.push(tr(Text::HotkeysNeedSettings).to_string());
        }
        (Self { shared, x11, portal: Mutex::new(portal), wayland }, warnings)
    }

    /// Takes the new keys at once.
    pub fn rebind(&self, cfg: HotkeyConfig) -> Vec<String> {
        let (bindings, mut warnings) = compile_bindings(&cfg);
        let changed = *self.shared.bindings.lock().unwrap() != bindings;
        *self.shared.bindings.lock().unwrap() = bindings.clone();
        if let Some(x) = &self.x11 {
            x.regrab(&bindings, self.shared.suspended.load(Ordering::SeqCst));
        }
        if self.wayland && changed {
            let mut portal = self.portal.lock().unwrap();
            *portal = None;
            if !bindings.is_empty() {
                *portal = Portal::start(self.shared.clone(), bindings.clone());
                if portal.is_none() {
                    warnings.push(tr(Text::HotkeysNeedSettings).to_string());
                }
            }
        }
        warnings
    }

    /// Lets keys through while the user is choosing a new key in Settings.
    pub fn set_suspended(&self, suspended: bool) {
        self.shared.suspended.store(suspended, Ordering::SeqCst);
        if let Some(x) = &self.x11 {
            let binds = self.shared.bindings.lock().unwrap().clone();
            x.regrab(&binds, suspended);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind(action: HotkeyAction, spec: &str) -> Binding {
        let (ctrl, alt, shift, win, key) = parse_hotkey(spec).unwrap();
        Binding { action, ctrl, alt, shift, win, key }
    }

    #[test]
    fn keys_are_found_by_their_place() {
        assert_eq!(parse_hotkey("F9").unwrap().4.code, 67);
        assert_eq!(parse_hotkey("F12").unwrap().4.code, 88);
        assert_eq!(parse_hotkey("F13").unwrap().4.code, 183);
        assert_eq!(parse_hotkey("M").unwrap().4, key(50, "m"));
        assert_eq!(parse_hotkey("Q").unwrap().4.code, 16);
        assert_eq!(parse_hotkey("0").unwrap().4.code, 11);
        assert_eq!(parse_hotkey("1").unwrap().4.code, 2);
        assert_eq!(parse_hotkey("Numpad0").unwrap().4, key(82, "KP_0"));
        assert_eq!(parse_hotkey("NumpadAdd").unwrap().4.code, 78);
        assert_eq!(parse_hotkey("PrintScreen").unwrap().4.xkb, "Print");
        assert_eq!(parse_hotkey("\\").unwrap().4.alt_code, Some(86));
        assert_eq!(parse_hotkey("VK186").unwrap().4.code, 39);
        assert_eq!(parse_hotkey("VK120").unwrap().4.code, 67);
        let (ctrl, alt, shift, win, k) = parse_hotkey("Ctrl+Shift+M").unwrap();
        assert!(ctrl && shift && !alt && !win);
        assert_eq!(k.code, 50);
        assert!(parse_hotkey("Ctrl+").is_none());
        assert!(parse_hotkey("F25").is_none());
    }

    #[test]
    fn desktop_trigger_names() {
        assert_eq!(bind(HotkeyAction::ToggleRecord, "F9").trigger(), "F9");
        assert_eq!(bind(HotkeyAction::ToggleMuteMic, "Ctrl+Shift+M").trigger(), "CTRL+SHIFT+m");
        assert_eq!(bind(HotkeyAction::SaveClip, "Alt+Numpad1").trigger(), "ALT+KP_1");
    }

    #[test]
    fn bare_keys_also_fire_with_shift_or_ctrl_held() {
        let g = grab_list(&[bind(HotkeyAction::ToggleRecord, "F9")]);
        let f9 = 67 + 8;
        for m in [0, SHIFT, CONTROL, SHIFT | CONTROL, LOCK, MOD2 | SHIFT] {
            assert!(g.contains(&(f9, m)), "missing {m}");
        }
        assert!(!g.contains(&(f9, MOD1)));
        // Ctrl+F9 has its own action: the bare F9 does not take it.
        let g = grab_list(&[bind(HotkeyAction::ToggleRecord, "F9"), bind(HotkeyAction::SaveClip, "Ctrl+F9")]);
        assert_eq!(g.iter().filter(|(k, m)| *k == f9 && *m == CONTROL).count(), 1);
    }

    #[test]
    fn presses_find_the_right_action() {
        let (tx, _rx) = mpsc::channel();
        let shared = Shared {
            bindings: Mutex::new(vec![bind(HotkeyAction::ToggleRecord, "F9"), bind(HotkeyAction::SaveClip, "Ctrl+F9")]),
            suspended: AtomicBool::new(false),
            last_fired: Mutex::new([None; 5]),
            tx: Mutex::new(tx),
        };
        assert_eq!(shared.find(67, false, false, false, false), Some(HotkeyAction::ToggleRecord));
        assert_eq!(shared.find(67, false, false, true, false), Some(HotkeyAction::ToggleRecord));
        assert_eq!(shared.find(67, true, false, false, false), Some(HotkeyAction::SaveClip));
        assert_eq!(shared.find(67, false, true, false, false), None);
        assert_eq!(shared.find(68, false, false, false, false), None);
    }

    #[test]
    fn one_press_fires_once() {
        let (tx, rx) = mpsc::channel();
        let shared = Shared {
            bindings: Mutex::new(Vec::new()),
            suspended: AtomicBool::new(false),
            last_fired: Mutex::new([None; 5]),
            tx: Mutex::new(tx),
        };
        shared.fire(HotkeyAction::SaveClip);
        shared.fire(HotkeyAction::SaveClip);
        shared.suspended.store(true, Ordering::SeqCst);
        shared.fire(HotkeyAction::ToggleRecord);
        assert_eq!(rx.try_iter().count(), 1);
    }
}
