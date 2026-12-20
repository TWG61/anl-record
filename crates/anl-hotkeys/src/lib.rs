//! Global hotkeys powered by a non-blocking Win32 `WH_KEYBOARD_LL` hook on a
//! dedicated message-loop thread.
//!
//! Why `WH_KEYBOARD_LL` instead of `RegisterHotKey`:
//! - Works even if another app (Discord, GeForce Experience, Steam) already registered F9/F10/F8.
//! - Single-key hotkeys (e.g. `F9`) still fire inside games while holding Shift (sprint) or Ctrl (crouch).
//! - Cleanly suspendable while the user is rebinding a key in Settings (so pressing `F9` binds `F9` instead of starting a recording).
//! - Callback finishes in <5 µs (never blocks input); actions run on a separate worker thread.

use anl_core::i18n::{fill, tr, Text};
use anl_core::HotkeyConfig;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleRecord = 1,
    TogglePause = 2,
    SaveClip = 3,
    ToggleMuteMic = 4,
}

#[derive(Debug, Clone, Copy)]
struct ParsedBinding {
    action: HotkeyAction,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    vk: u32,
    /// Optional alternate VK (e.g. Turkish-Q / ISO layout equivalents like VK_OEM_102).
    alt_vk: u32,
    /// Optional physical AT scan code match (e.g. 0x2B for physical ANSI Backslash on TR-Q).
    alt_scan: u32,
}

impl ParsedBinding {
    fn has_mods(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }
    fn matches_key(&self, vk: u32, scan: u32) -> bool {
        vk == self.vk
            || (self.alt_vk != 0 && vk == self.alt_vk)
            || (self.alt_scan != 0 && scan == self.alt_scan)
    }
}

/// Parse a human-readable hotkey like `"F9"`, `"Ctrl+Shift+M"`, `"Alt+F10"`, `"Numpad0"`, etc.
pub fn parse_hotkey(spec: &str) -> Option<(bool, bool, bool, bool, u32)> {
    let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
    let mut vk: Option<u32> = None;
    for part in spec.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let up = part.to_ascii_uppercase();
        match up.as_str() {
            "CTRL" | "CONTROL" => ctrl = true,
            "ALT" => alt = true,
            "SHIFT" => shift = true,
            "WIN" | "SUPER" | "META" => win = true,
            _ => vk = parse_vk(&up),
        }
    }
    vk.map(|k| (ctrl, alt, shift, win, k))
}

fn parse_vk(up: &str) -> Option<u32> {
    if let Some(rest) = up.strip_prefix("VK") {
        if let Ok(code) = rest.parse::<u32>() {
            if (1..255).contains(&code) {
                return Some(code);
            }
        }
    }
    if let Some(rest) = up.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(VK_F1.0 as u32 + (n - 1));
            }
        }
    }
    if let Some(rest) = up.strip_prefix("NUMPAD").or_else(|| up.strip_prefix("NUM")) {
        if let Ok(n) = rest.parse::<u32>() {
            if n <= 9 {
                return Some(VK_NUMPAD0.0 as u32 + n);
            }
        }
        match rest {
            "MULTIPLY" | "*" => return Some(VK_MULTIPLY.0 as u32),
            "ADD" | "+" => return Some(VK_ADD.0 as u32),
            "SUBTRACT" | "-" => return Some(VK_SUBTRACT.0 as u32),
            "DECIMAL" | "." => return Some(VK_DECIMAL.0 as u32),
            "DIVIDE" | "/" => return Some(VK_DIVIDE.0 as u32),
            _ => {}
        }
    }
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some(b as u32);
        }
    }
    match up {
        "SPACE" => Some(VK_SPACE.0 as u32),
        "TAB" => Some(VK_TAB.0 as u32),
        "ESC" | "ESCAPE" => Some(VK_ESCAPE.0 as u32),
        "INSERT" | "INS" => Some(VK_INSERT.0 as u32),
        "DELETE" | "DEL" => Some(VK_DELETE.0 as u32),
        "HOME" => Some(VK_HOME.0 as u32),
        "END" => Some(VK_END.0 as u32),
        "PAGEUP" | "PGUP" => Some(VK_PRIOR.0 as u32),
        "PAGEDOWN" | "PGDN" => Some(VK_NEXT.0 as u32),
        "PRINTSCREEN" | "PRTSC" => Some(VK_SNAPSHOT.0 as u32),
        "SCROLLLOCK" => Some(VK_SCROLL.0 as u32),
        "PAUSE" => Some(VK_PAUSE.0 as u32),
        "BACKSPACE" => Some(VK_BACK.0 as u32),
        "UP" | "ARROWUP" => Some(VK_UP.0 as u32),
        "DOWN" | "ARROWDOWN" => Some(VK_DOWN.0 as u32),
        "LEFT" | "ARROWLEFT" => Some(VK_LEFT.0 as u32),
        "RIGHT" | "ARROWRIGHT" => Some(VK_RIGHT.0 as u32),
        "MINUS" | "-" => Some(VK_OEM_MINUS.0 as u32),
        "EQUAL" | "=" => Some(VK_OEM_PLUS.0 as u32),
        "BRACKETLEFT" | "[" => Some(VK_OEM_4.0 as u32),
        "BRACKETRIGHT" | "]" => Some(VK_OEM_6.0 as u32),
        "SEMICOLON" | ";" => Some(VK_OEM_1.0 as u32),
        "QUOTE" | "'" => Some(VK_OEM_7.0 as u32),
        "COMMA" | "," => Some(VK_OEM_COMMA.0 as u32),
        "PERIOD" | "." => Some(VK_OEM_PERIOD.0 as u32),
        "SLASH" | "/" => Some(VK_OEM_2.0 as u32),
        "BACKSLASH" | "\\" => Some(VK_OEM_5.0 as u32),
        "INTLBACKSLASH" | "<" | ">" => Some(VK_OEM_102.0 as u32),
        "BACKQUOTE" | "`" => Some(VK_OEM_3.0 as u32),
        _ => None,
    }
}

/// Resolve physical AT scan code & ISO/TR-Q alternate VK for US OEM key specs
/// so keys bound via JS `KeyboardEvent.code` (like `Backslash` on Turkish-Q) always fire.
fn oem_alternates(vk: u32) -> (u32, u32) {
    match vk {
        x if x == VK_OEM_5.0 as u32 => (VK_OEM_102.0 as u32, 0x2B), // ANSI Backslash (0x2B) or ISO <> (VK_OEM_102)
        x if x == VK_OEM_102.0 as u32 => (VK_OEM_5.0 as u32, 0x56),
        x if x == VK_OEM_MINUS.0 as u32 => (0, 0x0C),
        x if x == VK_OEM_PLUS.0 as u32 => (0, 0x0D),
        x if x == VK_OEM_4.0 as u32 => (0, 0x1A),
        x if x == VK_OEM_6.0 as u32 => (0, 0x1B),
        x if x == VK_OEM_1.0 as u32 => (0, 0x27),
        x if x == VK_OEM_7.0 as u32 => (0, 0x28),
        x if x == VK_OEM_3.0 as u32 => (0, 0x29),
        x if x == VK_OEM_COMMA.0 as u32 => (0, 0x33),
        x if x == VK_OEM_PERIOD.0 as u32 => (0, 0x34),
        x if x == VK_OEM_2.0 as u32 => (0, 0x35),
        _ => (0, 0),
    }
}

struct KeyState {
    /// True while a VK is currently held down (strict key-down edge detection).
    is_down: [bool; 256],
    /// Timestamp of latest WM_KEYDOWN per VK. Auto-clears stale stuck keys only after 1200 ms
    /// without repeat/keyup (e.g. if UAC or an elevated window swallowed WM_KEYUP).
    last_down: [Option<Instant>; 256],
    /// Short per-action debounce (200 ms) so a single press can never trigger twice.
    last_fired: [Option<Instant>; 5],
}

impl KeyState {
    fn new() -> Self {
        Self {
            is_down: [false; 256],
            last_down: [None; 256],
            last_fired: [None; 5],
        }
    }
    fn reset(&mut self) {
        self.is_down = [false; 256];
        self.last_down = [None; 256];
    }
}

struct HookShared {
    bindings: Mutex<Vec<ParsedBinding>>,
    state: Mutex<KeyState>,
    suspended: AtomicBool,
    action_tx: Sender<HotkeyAction>,
}

static HOOK_SHARED: Mutex<Option<Arc<HookShared>>> = Mutex::new(None);

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}

const WM_REBIND_HOTKEYS: u32 = WM_APP + 77;

fn should_register_os_hotkey(b: &ParsedBinding) -> bool {
    // Register Function keys (F1..F24) and modifier combos via RegisterHotKey as a UIPI-crossing
    // backup (works even inside elevated Admin games!) without swallowing normal typing keys.
    let is_fn_key = b.vk >= VK_F1.0 as u32 && b.vk <= VK_F24.0 as u32;
    b.has_mods() || is_fn_key
}

unsafe fn sync_os_hotkeys(shared: &HookShared) {
    for id in 1..=4 {
        let _ = UnregisterHotKey(None, id);
    }
    if shared.suspended.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(binds) = shared.bindings.lock() {
        for b in binds.iter() {
            if !should_register_os_hotkey(b) {
                continue;
            }
            let mut mods = MOD_NOREPEAT;
            if b.ctrl {
                mods |= MOD_CONTROL;
            }
            if b.alt {
                mods |= MOD_ALT;
            }
            if b.shift {
                mods |= MOD_SHIFT;
            }
            if b.win {
                mods |= MOD_WIN;
            }
            let _ = RegisterHotKey(None, b.action as i32, mods, b.vk);
        }
    }
}

fn try_fire_action(shared: &HookShared, action: HotkeyAction, now: Instant) -> bool {
    let idx = action as usize;
    let allow = if let Ok(mut st) = shared.state.try_lock() {
        let ok = st
            .last_fired
            .get(idx)
            .and_then(|t| *t)
            .map(|prev| now.duration_since(prev) >= Duration::from_millis(200))
            .unwrap_or(true);
        if ok && idx < st.last_fired.len() {
            st.last_fired[idx] = Some(now);
        }
        ok
    } else {
        true
    };
    if allow {
        let _ = shared.action_tx.send(action);
    }
    allow
}

/// Core key-event processor shared by `WH_KEYBOARD_LL` and deterministic tests.
/// Returns `true` if the event should be swallowed (bound bare F10 menu-trap guard).
fn handle_key_event(
    shared: &HookShared,
    vk: u32,
    scan: u32,
    is_down: bool,
    is_up: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
) -> bool {
    let mut swallow_sys_f10 = false;
    if vk >= 256 {
        return false;
    }
    if is_up {
        if let Ok(mut st) = shared.state.try_lock() {
            st.is_down[vk as usize] = false;
            st.last_down[vk as usize] = None;
        }
        if vk == VK_F10.0 as u32 && !shared.suspended.load(Ordering::Relaxed) {
            if let Ok(binds) = shared.bindings.try_lock() {
                if binds.iter().any(|b| b.vk == VK_F10.0 as u32 && !b.has_mods()) {
                    swallow_sys_f10 = true;
                }
            }
        }
        return swallow_sys_f10;
    }

    if is_down && !shared.suspended.load(Ordering::Relaxed) {
        let now = Instant::now();
        let first_press = if let Ok(mut st) = shared.state.try_lock() {
            let idx = vk as usize;
            let is_repeat = st.is_down[idx]
                && st.last_down[idx]
                    .map(|prev| now.duration_since(prev) < Duration::from_millis(1200))
                    .unwrap_or(false);
            st.is_down[idx] = true;
            st.last_down[idx] = Some(now);
            !is_repeat
        } else {
            false
        };
        if first_press {
            if let Ok(binds) = shared.bindings.try_lock() {
                let matched = binds
                    .iter()
                    .find(|b| {
                        b.matches_key(vk, scan)
                            && b.has_mods()
                            && b.ctrl == ctrl
                            && b.alt == alt
                            && b.shift == shift
                            && b.win == win
                    })
                    .or_else(|| {
                        binds
                            .iter()
                            .find(|b| b.matches_key(vk, scan) && !b.has_mods() && !alt && !win)
                    });
                if let Some(b) = matched {
                    if vk == VK_F10.0 as u32 && !b.has_mods() {
                        swallow_sys_f10 = true;
                    }
                    try_fire_action(shared, b.action, now);
                }
            }
        } else if vk == VK_F10.0 as u32 {
            if let Ok(binds) = shared.bindings.try_lock() {
                if binds.iter().any(|b| b.vk == VK_F10.0 as u32 && !b.has_mods()) {
                    swallow_sys_f10 = true;
                }
            }
        }
    }
    swallow_sys_f10
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut swallow_sys_f10 = false;
    if code == HC_ACTION as i32 {
        let msg = wparam.0 as u32;
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if is_down || is_up {
            if let Ok(guard) = HOOK_SHARED.try_lock() {
                if let Some(shared) = guard.as_ref() {
                    let ctrl = key_down(VK_LCONTROL) || key_down(VK_RCONTROL);
                    let alt = key_down(VK_LMENU) || key_down(VK_RMENU);
                    let shift = key_down(VK_LSHIFT) || key_down(VK_RSHIFT);
                    let win = key_down(VK_LWIN) || key_down(VK_RWIN);
                    swallow_sys_f10 = handle_key_event(shared, kb.vkCode, kb.scanCode, is_down, is_up, ctrl, alt, shift, win);
                }
            }
        }
    }
    if swallow_sys_f10 {
        return LRESULT(1);
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn compile_bindings(cfg: &HotkeyConfig) -> (Vec<ParsedBinding>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let entries = [
        (HotkeyAction::ToggleRecord, Text::MenuRecord, cfg.record.as_str()),
        (HotkeyAction::TogglePause, Text::MenuPause, cfg.pause.as_str()),
        (HotkeyAction::SaveClip, Text::MenuClip, cfg.save_clip.as_str()),
        (HotkeyAction::ToggleMuteMic, Text::MenuMic, cfg.mute_mic.as_str()),
    ];
    for (action, label, spec) in entries {
        let s = spec.trim();
        if s.is_empty() {
            continue;
        }
        match parse_hotkey(s) {
            Some((ctrl, alt, shift, win, vk)) => {
                if out.iter().any(|b: &ParsedBinding| {
                    b.vk == vk && b.ctrl == ctrl && b.alt == alt && b.shift == shift && b.win == win
                }) {
                    warnings.push(fill(Text::KeyConflict, &[&tr(label), &s]));
                }
                let (alt_vk, alt_scan) = oem_alternates(vk);
                log::info!(
                    "hotkey bound: {label:?} -> '{s}' (vk=0x{vk:02X}, alt_vk=0x{alt_vk:02X}, scan=0x{alt_scan:02X}, mods={ctrl}/{alt}/{shift}/{win})"
                );
                out.push(ParsedBinding { action, ctrl, alt, shift, win, vk, alt_vk, alt_scan });
            }
            None => warnings.push(fill(Text::KeyInvalid, &[&tr(label), &s])),
        }
    }
    (out, warnings)
}

pub struct HotkeyManager {
    shared: Arc<HookShared>,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HotkeyManager {
    pub fn start<F>(initial: HotkeyConfig, on_action: F) -> (Self, Vec<String>)
    where
        F: Fn(HotkeyAction) + Send + 'static,
    {
        let (bindings, warnings) = compile_bindings(&initial);
        let (action_tx, action_rx) = mpsc::channel::<HotkeyAction>();
        let shared = Arc::new(HookShared {
            bindings: Mutex::new(bindings),
            state: Mutex::new(KeyState::new()),
            suspended: AtomicBool::new(false),
            action_tx,
        });
        *HOOK_SHARED.lock().unwrap() = Some(shared.clone());

        // Worker thread executes actions completely off the hook thread.
        std::thread::Builder::new()
            .name("anl-hotkey-dispatch".into())
            .spawn(move || {
                for act in action_rx {
                    log::info!("global hotkey fired: {act:?}");
                    on_action(act);
                }
            })
            .ok();

        let (tid_tx, tid_rx) = mpsc::channel::<u32>();
        let shared_hook = shared.clone();
        let join = std::thread::Builder::new()
            .name("anl-hotkey-hook".into())
            .spawn(move || unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let tid = windows::Win32::System::Threading::GetCurrentThreadId();
                let hmod = GetModuleHandleW(None).ok().map(Into::into);
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hmod, 0);
                if let Err(e) = &hook {
                    log::error!("SetWindowsHookExW(WH_KEYBOARD_LL) failed: {e}");
                }
                sync_os_hotkeys(&shared_hook);
                let _ = tid_tx.send(tid);

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY {
                        let act = match msg.wParam.0 as i32 {
                            1 => Some(HotkeyAction::ToggleRecord),
                            2 => Some(HotkeyAction::TogglePause),
                            3 => Some(HotkeyAction::SaveClip),
                            4 => Some(HotkeyAction::ToggleMuteMic),
                            _ => None,
                        };
                        if let Some(a) = act {
                            if !shared_hook.suspended.load(Ordering::Relaxed) {
                                try_fire_action(&shared_hook, a, Instant::now());
                            }
                        }
                        continue;
                    } else if msg.message == WM_REBIND_HOTKEYS {
                        sync_os_hotkeys(&shared_hook);
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                for id in 1..=4 {
                    let _ = UnregisterHotKey(None, id);
                }
                if let Ok(hh) = hook {
                    let _ = UnhookWindowsHookEx(hh);
                }
            })
            .expect("spawn hotkey hook thread");

        let thread_id = tid_rx.recv().unwrap_or(0);
        (Self { shared, thread_id, join: Some(join) }, warnings)
    }

    /// Rebind hotkeys instantaneously without restarting the hook.
    pub fn rebind(&self, cfg: HotkeyConfig) -> Vec<String> {
        let (bindings, warnings) = compile_bindings(&cfg);
        *self.shared.bindings.lock().unwrap() = bindings;
        self.shared.state.lock().unwrap().reset();
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_REBIND_HOTKEYS, WPARAM(0), LPARAM(0));
            }
        }
        warnings
    }

    /// Temporarily pause global hotkey firing while the user is choosing a new key in Settings.
    pub fn set_suspended(&self, suspended: bool) {
        self.shared.suspended.store(suspended, Ordering::SeqCst);
        if !suspended {
            self.shared.state.lock().unwrap().reset();
        }
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_REBIND_HOTKEYS, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Feed a synthetic key-down / key-up event through the exact same edge-detection,
    /// repeat-suppression, 200 ms debounce, and dispatch worker pipeline (for headless testing).
    pub fn inject_key_event(&self, vk: u32, scan: u32, is_down: bool) {
        handle_key_event(&self.shared, vk, scan, is_down, !is_down, false, false, false, false);
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        *HOOK_SHARED.lock().unwrap() = None;
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
