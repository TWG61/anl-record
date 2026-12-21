//! What the app does through Windows itself: one running copy, bringing the window to the
//! front, hiding it from screen capture, Explorer, the folder dialog and the area picker.

use anl_capture::PickedRegion;
use anl_core::i18n::{tr, Text};
use anl_hotkeys::HotkeyAction;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};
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

pub use crate::bootstrap::init_runtime;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The named single-instance mutex and wake-up event of the running copy.
pub struct Instance {
    mutex: Option<HANDLE>,
    wake: Option<HANDLE>,
}

// Kernel handles may be used from any thread.
unsafe impl Send for Instance {}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            for h in [self.wake, self.mutex].into_iter().flatten() {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// `None` if AnL Record already runs: that copy was told to show its window (unless this
/// start is a quiet one at logon) and this process should end at once (< 2 ms).
pub fn single_instance(quiet: bool) -> Option<Instance> {
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\AnLRecord_SingleInstance_Mutex")) else {
            // Without the mutex there is no way to tell; run rather than refuse to start.
            return Some(Instance { mutex: None, wake: None });
        };
        let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let wake = CreateEventW(None, false, false, w!("Local\\AnLRecord_Wakeup_Event")).ok();
        if already_exists {
            // Let the running copy take the foreground cleanly, then wake it.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if let Some(ev) = wake {
                if !quiet {
                    let _ = SetEvent(ev);
                }
                let _ = CloseHandle(ev);
            }
            let _ = CloseHandle(mutex);
            return None;
        }
        Some(Instance { mutex: Some(mutex), wake })
    }
}

impl Instance {
    /// Calls `on_start(None)` whenever AnL Record is started again (0% CPU while waiting).
    /// Keeps the mutex for as long as the process runs.
    pub fn listen(self, on_start: impl Fn(Option<HotkeyAction>) + Send + 'static) {
        let Some(ev) = self.wake else {
            std::mem::forget(self);
            return;
        };
        let raw = ev.0 as isize;
        std::mem::forget(self);
        std::thread::Builder::new()
            .name("anl-single-inst".into())
            .spawn(move || loop {
                if unsafe { WaitForSingleObject(HANDLE(raw as *mut _), INFINITE) }.0 != 0 {
                    break;
                }
                log::info!("[SINGLE-INSTANCE] Second launch detected -> restoring existing window");
                on_start(None);
            })
            .ok();
    }
}

pub fn bring_to_front(win: &WebviewWindow) {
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
pub fn fullscreen_app_active() -> bool {
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|s| s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE)
}

/// Visible (`WDA_NONE`, the default, also in a Discord stream) or left out of every screen
/// capture (`WDA_EXCLUDEFROMCAPTURE`, only when the user asked and a recording runs).
pub fn hide_from_capture(win: &WebviewWindow, hide: bool) {
    if let Ok(hwnd_raw) = win.hwnd() {
        let hwnd = HWND(hwnd_raw.0);
        let affinity = if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe {
            if let Err(e) = SetWindowDisplayAffinity(hwnd, affinity) {
                log::warn!("SetWindowDisplayAffinity({affinity:?}) failed: {e}");
            }
        }
    }
}

fn plain(p: &Path) -> String {
    p.display().to_string().trim_start_matches("\\\\?\\").to_string()
}

/// "Windows 10 22H2 (19045)", for problem reports.
pub fn os_name() -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let read = |name: windows::core::PCWSTR| {
        let mut buf = [0u16; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()
        .map(|_| String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
        .unwrap_or_default()
    };
    let build = read(w!("CurrentBuild"));
    // Windows 11 still calls itself "Windows 10" in ProductName.
    let major = if build.parse::<u32>().unwrap_or(0) >= 22000 { "Windows 11" } else { "Windows 10" };
    format!("{major} {} ({build})", read(w!("DisplayVersion")))
}

/// Opens the folder of `file` in Explorer with the file selected.
pub fn reveal(file: &Path) -> Result<(), String> {
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", plain(file)))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opens `file` in the program Windows uses for it.
pub fn open(file: &Path) -> Result<(), String> {
    std::process::Command::new("cmd")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/C", "start", "", &plain(file)])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opens a web address in the browser.
pub fn open_url(url: &str) -> Result<(), String> {
    std::process::Command::new("explorer")
        .creation_flags(CREATE_NO_WINDOW)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn pick_folder() -> Result<Option<String>, String> {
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

/// The dimmed full-screen layer where the user drags out an area; `None` if cancelled.
pub fn pick_region(app: &AppHandle) -> Result<Option<PickedRegion>, String> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    std::thread::sleep(Duration::from_millis(120));
    let res = anl_capture::pick_region().map_err(|e| e.to_string());
    if let Some(w) = app.get_webview_window("main") {
        crate::sync_window_capture_visibility(app);
        let _ = w.show();
        let _ = w.set_focus();
    }
    res
}
