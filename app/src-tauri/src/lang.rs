//! Which language the app speaks: the one chosen in Settings, else the one chosen in the
//! installer, else the Windows display language, else English.

use anl_core::i18n::Lang;
use windows::core::w;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

pub fn resolve(chosen: Option<Lang>) -> Lang {
    chosen
        .or_else(installer_lang)
        .or_else(|| Lang::from_langid(unsafe { GetUserDefaultUILanguage() }))
        .unwrap_or(Lang::En)
}

/// The installer stores its language as a decimal Windows language id, for example "1034".
fn installer_lang() -> Option<Lang> {
    let mut buf = [0u16; 16];
    let mut size = std::mem::size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\app.anlrecord.desktop"),
            w!("InstallerLanguage"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    String::from_utf16_lossy(&buf).trim_end_matches('\0').parse().ok().and_then(Lang::from_langid)
}