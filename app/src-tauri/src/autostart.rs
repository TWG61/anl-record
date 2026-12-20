//! "Open when the computer starts": the app's entry in the current user's Windows startup list.
//! Windows keeps the only copy of this setting, so it always matches what Task Manager shows.

use tauri::AppHandle;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};

/// Passed by Windows at logon: wait next to the clock without opening the window.
pub const QUIET_ARG: &str = "--tray";

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Task Manager notes here which entries the user has turned off.
const APPROVED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");

fn entry_name(app: &AppHandle) -> HSTRING {
    HSTRING::from(&app.package_info().name)
}

fn command() -> std::io::Result<String> {
    Ok(format!("\"{}\" {QUIET_ARG}", std::env::current_exe()?.display()))
}

fn registered(name: &HSTRING) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }
        .ok()
        .ok()?;
    Some(String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
}

/// The first byte is odd when the entry was turned off in Task Manager.
fn turned_off(name: &HSTRING) -> bool {
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, APPROVED, name, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }
        .is_ok()
        && buf[0] & 1 == 1
}

fn delete(key: PCWSTR, name: &HSTRING) -> Result<(), WIN32_ERROR> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) } {
        e if e.is_ok() || e == ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(e),
    }
}

fn register(name: &HSTRING) -> Result<(), String> {
    let data: Vec<u16> = command().map_err(|e| e.to_string())?.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, RUN, name, REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32) }
        .ok()
        .map_err(|e| e.message())
}

pub fn enabled(app: &AppHandle) -> bool {
    let name = entry_name(app);
    registered(&name).is_some() && !turned_off(&name)
}

pub fn set(app: &AppHandle, on: bool) -> Result<(), String> {
    let name = entry_name(app);
    if on {
        register(&name)?;
    } else {
        delete(RUN, &name).map_err(|e| e.to_hresult().message())?;
    }
    delete(APPROVED, &name).map_err(|e| e.to_hresult().message())
}

/// The app was moved: an entry that points to a file that is gone would never start it again.
pub fn repair(app: &AppHandle) {
    let name = entry_name(app);
    let Some(old) = registered(&name) else { return };
    let file = old.trim_start_matches('"').split('"').next().unwrap_or_default();
    if !std::path::Path::new(file).exists() {
        if let Err(e) = register(&name) {
            log::warn!("startup entry could not be corrected: {e}");
        }
    }
}
