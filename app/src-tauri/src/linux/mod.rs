//! What the app does through the Linux desktop: one running copy (which also takes the
//! command-line switches a desktop shortcut can send), the file manager, the desktop's
//! own dialogs (through the portal) and the area picker.

pub mod autostart;
pub mod lang;

use anl_capture::PickedRegion;
use anl_core::i18n::{tr, Text};
use anl_hotkeys::HotkeyAction;
use serde::Deserialize;
use std::io::{ErrorKind, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// FFmpeg is installed next to the program (deb, rpm) or inside the AppImage; nothing to unpack.
pub fn init_runtime() -> Result<Option<PathBuf>, String> {
    Ok(None)
}

// ─────────────────────────── One running copy ───────────────────────────

/// An abstract socket: it belongs to the running process and disappears with it, so a
/// crash never leaves a stale lock behind.
fn address() -> std::io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(format!("anl-record-{}", unsafe { libc::getuid() }))
}

pub struct Instance(Option<UnixListener>);

/// Set for the copy started after an update, which may begin before the old one has ended.
const RESTARTED: &str = "ANL_RECORD_RESTARTED";

/// Starts the updated app and ends this one.
pub fn restart_after_update(app: &AppHandle) -> ! {
    std::env::set_var(RESTARTED, "1");
    app.restart()
}

/// `None` if AnL Record already runs: this start's switches (`--save-clip`, `--tray`, ...)
/// were handed to that copy and this process should end.
pub fn single_instance(_quiet: bool) -> Option<Instance> {
    let Ok(addr) = address() else { return Some(Instance(None)) };
    let mut bound = UnixListener::bind_addr(&addr);
    if std::env::var_os(RESTARTED).is_some() {
        std::env::remove_var(RESTARTED);
        // The old copy is still ending: wait for it rather than hand over to it.
        for _ in 0..60 {
            if !matches!(&bound, Err(e) if e.kind() == ErrorKind::AddrInUse) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            bound = UnixListener::bind_addr(&addr);
        }
    }
    match bound {
        Ok(l) => Some(Instance(Some(l))),
        Err(e) if e.kind() == ErrorKind::AddrInUse => match UnixStream::connect_addr(&addr) {
            Ok(mut s) => {
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                let args: Vec<String> = std::env::args().skip(1).collect();
                let _ = s.write_all(args.join("\n").as_bytes());
                None
            }
            Err(e) => {
                log::warn!("single instance: {e}");
                Some(Instance(None))
            }
        },
        Err(e) => {
            log::warn!("single instance: {e}");
            Some(Instance(None))
        }
    }
}

/// What a second start asked for: its shortcut switches, else the window (unless quiet).
fn wanted(message: &str) -> (Vec<HotkeyAction>, bool) {
    let actions: Vec<HotkeyAction> = message.lines().filter_map(|l| HotkeyAction::from_switch(l.trim())).collect();
    let quiet = message.lines().any(|l| l.trim() == crate::autostart::QUIET_ARG);
    let show = actions.is_empty() && !quiet;
    (actions, show)
}

impl Instance {
    /// Calls `on_start(None)` to show the window or `on_start(Some(action))` whenever
    /// AnL Record is started again.
    pub fn listen(self, on_start: impl Fn(Option<HotkeyAction>) + Send + 'static) {
        let Some(listener) = self.0 else { return };
        std::thread::Builder::new()
            .name("anl-single-inst".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    let Ok(s) = conn else { continue };
                    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut msg = String::new();
                    let _ = s.take(4096).read_to_string(&mut msg);
                    let (actions, show) = wanted(&msg);
                    log::info!("[SINGLE-INSTANCE] started again: {actions:?} show={show}");
                    if show {
                        on_start(None);
                    }
                    for a in actions {
                        on_start(Some(a));
                    }
                }
            })
            .ok();
    }
}

// ─────────────────────────── The window ───────────────────────────

pub fn bring_to_front(win: &WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

/// True while a full-screen game or video owns the screen, so nothing may steal its focus.
pub fn fullscreen_app_active() -> bool {
    anl_capture::fullscreen_active()
}

/// Linux has no way to leave one window out of screen capture.
pub fn hide_from_capture(_win: &WebviewWindow, _hide: bool) {}

/// "Ubuntu 24.04.1 LTS, Wayland, GNOME", for problem reports.
pub fn os_name() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let distro = release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_else(|| "Linux".into());
    let session = format!("{:?}", anl_capture::session());
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    [distro, session, desktop].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

// ─────────────────────────── Files and links ───────────────────────────

/// A program started from the app, without what the AppImage set up for its own libraries
/// (those would break a file manager or browser built against the system's).
fn program(name: &str) -> Command {
    let mut c = Command::new(name);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if std::env::var_os("APPIMAGE").is_some() {
        for v in [
            "LD_LIBRARY_PATH",
            "LD_PRELOAD",
            "GDK_PIXBUF_MODULE_FILE",
            "GDK_PIXBUF_MODULEDIR",
            "GIO_EXTRA_MODULES",
            "GIO_MODULE_DIR",
            "GSETTINGS_SCHEMA_DIR",
            "GST_PLUGIN_PATH",
            "GST_PLUGIN_SYSTEM_PATH",
            "GST_PLUGIN_SYSTEM_PATH_1_0",
            "GTK_DATA_PREFIX",
            "GTK_EXE_PREFIX",
            "GTK_IM_MODULE_FILE",
            "GTK_PATH",
            "PYTHONHOME",
            "PYTHONPATH",
            "PERLLIB",
            "QT_PLUGIN_PATH",
        ] {
            c.env_remove(v);
        }
    }
    c
}

/// Runs `cmd` and waits briefly: a missing program or one that fails at once is an error.
fn run(mut cmd: Command) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(s.to_string()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    // Still running after a second: it opened something (some openers stay).
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn file_uri(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.as_os_str().as_encoded_bytes() {
        match *b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => s.push(*b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // file://host/path: only the local host is ours.
    let rest = &rest[rest.find('/')?..];
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(b) = hex {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    futures_lite::future::block_on(f)
}

/// Opens the folder of `file` in the file manager with the file selected.
pub fn reveal(file: &Path) -> Result<(), String> {
    let uri = file_uri(file);
    let shown = block_on(async {
        let conn = zbus::Connection::session().await?;
        conn.call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowItems",
            &(vec![uri.as_str()], ""),
        )
        .await
        .map(|_| ())
    });
    match shown {
        Ok(()) => Ok(()),
        Err(e) => {
            log::info!("FileManager1.ShowItems: {e}; opening the folder instead");
            let dir = file.parent().unwrap_or(file);
            let mut c = program("xdg-open");
            c.arg(dir);
            run(c)
        }
    }
}

/// Opens `file` in the program the desktop uses for it.
pub fn open(file: &Path) -> Result<(), String> {
    let by_portal: Result<(), ashpd::Error> = block_on(async {
        let f = std::fs::File::open(file)?;
        ashpd::desktop::open_uri::OpenFileRequest::default().ask(false).send_file(&f).await?;
        Ok(())
    });
    if let Err(e) = by_portal {
        log::info!("OpenURI.OpenFile: {e}; trying xdg-open");
        let mut c = program("xdg-open");
        c.arg(file);
        return run(c);
    }
    Ok(())
}

/// Opens a web address in the browser.
pub fn open_url(url: &str) -> Result<(), String> {
    let by_portal: Result<(), ashpd::Error> = block_on(async {
        let uri = ashpd::Uri::parse(url)?;
        ashpd::desktop::open_uri::OpenFileRequest::default().send_uri(&uri).await?;
        Ok(())
    });
    if let Err(e) = by_portal {
        log::info!("OpenURI.OpenURI: {e}; trying xdg-open");
        let mut c = program("xdg-open");
        c.arg(url);
        return run(c);
    }
    Ok(())
}

/// The desktop's folder dialog (through the portal, else zenity or kdialog).
pub fn pick_folder() -> Result<Option<String>, String> {
    let title = tr(Text::PickFolder);
    let by_portal = block_on(async {
        let req = ashpd::desktop::file_chooser::SelectedFiles::open_file()
            .title(title)
            .modal(true)
            .directory(true)
            .send()
            .await?;
        req.response()
    });
    match by_portal {
        Ok(files) => return Ok(files.uris().first().and_then(|u| uri_path(u.as_str())).map(|p| p.display().to_string())),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => return Ok(None),
        Err(e) => log::info!("FileChooser portal: {e}; trying zenity and kdialog"),
    }
    for (prog, args) in [
        ("zenity", vec!["--file-selection", "--directory", "--title", title]),
        ("kdialog", vec!["--getexistingdirectory", ".", "--title", title]),
    ] {
        let Ok(out) = program(prog).args(&args).stdout(Stdio::piped()).output() else { continue };
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok((out.status.success() && !s.is_empty()).then_some(s));
    }
    Err(tr(Text::NoFolderDialog).into())
}

// ─────────────────────────── Area picker ───────────────────────────

const REGION: &str = "region";

/// Where the picker window sends what was dragged out.
static PICKED: Mutex<Option<Sender<Option<Dragged>>>> = Mutex::new(None);

/// Pixels of the monitor under the picker window.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Dragged {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// From the picker window: the area, or `None` when cancelled.
pub fn region_picked(app: &AppHandle, area: Option<Dragged>) {
    if let Some(tx) = PICKED.lock().unwrap().take() {
        let _ = tx.send(area);
    }
    if let Some(w) = app.get_webview_window(REGION) {
        let _ = w.destroy();
    }
}

/// The still picture under the picker where windows cannot be see-through (X11 without a
/// compositing manager): width and height (u32 little-endian), then RGBA rows.
pub fn region_backdrop(app: &AppHandle) -> Vec<u8> {
    if anl_capture::compositing() {
        return Vec::new();
    }
    let Some(m) = app.get_webview_window(REGION).and_then(|w| w.current_monitor().ok().flatten()) else {
        return Vec::new();
    };
    let (p, s) = (m.position(), m.size());
    match anl_capture::screenshot(p.x, p.y, s.width, s.height) {
        Some((w, h, rgba)) => {
            let mut out = Vec::with_capacity(8 + rgba.len());
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&rgba);
            out
        }
        None => Vec::new(),
    }
}

/// A dimmed full-screen window on the monitor of the app's window where the user drags
/// out an area; `None` if cancelled.
pub fn pick_region(app: &AppHandle) -> Result<Option<PickedRegion>, String> {
    let main = app.get_webview_window("main");
    let monitor = main
        .as_ref()
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or_else(|| tr(Text::NoMonitor).to_string())?;
    let (pos, size, scale) = (*monitor.position(), *monitor.size(), monitor.scale_factor());

    let (tx, rx) = mpsc::channel();
    *PICKED.lock().unwrap() = Some(tx);
    if let Some(old) = app.get_webview_window(REGION) {
        let _ = old.destroy();
    }
    if let Some(w) = &main {
        let _ = w.hide();
    }
    // Let the window disappear before a still picture of the screen is taken.
    std::thread::sleep(Duration::from_millis(150));

    let built = WebviewWindowBuilder::new(app, REGION, WebviewUrl::App("index.html".into()))
        .title("AnL Record")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(true)
        .position(pos.x as f64 / scale, pos.y as f64 / scale)
        .inner_size(size.width as f64 / scale, size.height as f64 / scale)
        .fullscreen(true)
        .build();
    let result = match built {
        Ok(w) => {
            w.on_window_event(|ev| {
                if matches!(ev, WindowEvent::Destroyed) {
                    if let Some(tx) = PICKED.lock().unwrap().take() {
                        let _ = tx.send(None);
                    }
                }
            });
            // Nobody waits forever: a picker that never answers counts as cancelled.
            let got = rx.recv_timeout(Duration::from_secs(600)).ok().flatten();
            if let Some(w) = app.get_webview_window(REGION) {
                let _ = w.destroy();
            }
            Ok(got)
        }
        Err(e) => Err(e.to_string()),
    };
    *PICKED.lock().unwrap() = None;

    if let Some(w) = &main {
        let _ = w.show();
        let _ = w.set_focus();
    }
    let Some(area) = result? else { return Ok(None) };
    // The capture numbers monitors like anl_capture::monitors(); find this one there.
    let index = anl_capture::monitors().iter().position(|m| m.x == pos.x && m.y == pos.y).unwrap_or(0);
    Ok(Some(PickedRegion {
        monitor: index as u32,
        x: area.x.clamp(0, size.width as i32 - 2),
        y: area.y.clamp(0, size.height as i32 - 2),
        width: area.width.clamp(2, size.width),
        height: area.height.clamp(2, size.height),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_start_switches() {
        let (a, show) = wanted("");
        assert!(a.is_empty() && show);
        let (a, show) = wanted("--save-clip");
        assert_eq!(a, vec![HotkeyAction::SaveClip]);
        assert!(!show);
        let (a, show) = wanted("--tray");
        assert!(a.is_empty() && !show);
        let (a, _) = wanted("--toggle-record\n--toggle-mic\n");
        assert_eq!(a, vec![HotkeyAction::ToggleRecord, HotkeyAction::ToggleMuteMic]);
    }

    #[test]
    fn file_uris_round_trip() {
        let p = Path::new("/home/ayşe/Videolar/AnL Record/oyun #1.mp4");
        let uri = file_uri(p);
        assert_eq!(uri, "file:///home/ay%C5%9Fe/Videolar/AnL%20Record/oyun%20%231.mp4");
        assert_eq!(uri_path(&uri).as_deref(), Some(p));
        assert_eq!(uri_path("file://localhost/tmp/a%20b").as_deref(), Some(Path::new("/tmp/a b")));
        assert_eq!(uri_path("https://example.com/x"), None);
    }
}
