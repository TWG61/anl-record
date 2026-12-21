//! Laptops with two graphics chips: the built-in one drives the screen, the graphics card
//! renders games. When Windows (or the graphics driver) makes a program prefer the graphics
//! card, it lists the screen under that card, and copying the screen there fails with
//! DXGI_ERROR_UNSUPPORTED (0x887A0004). Asking for the power-saving chip for this program,
//! as Windows' own graphics settings page does, keeps the screen where it really is. Games
//! are not affected; the recording can still use the graphics card's encoder.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};

const KEY: PCWSTR = w!("Software\\Microsoft\\DirectX\\UserGpuPreferences");

/// HRESULT of `DuplicateOutput` when the screen belongs to the other chip.
pub const SCREEN_ON_OTHER_GPU: i32 = 0x887A0004_u32 as i32;

/// The value stored for this program, e.g. "GpuPreference=2;".
fn stored(name: &HSTRING) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }
        .ok()
        .ok()?;
    Some(String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
}

/// Must run before the program first uses DXGI. Leaves a choice the user made in Windows'
/// graphics settings alone; returns true if this program now prefers the power-saving chip.
pub fn prefer_display_gpu() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let name = HSTRING::from(exe.as_os_str());
    if let Some(v) = stored(&name) {
        return v.replace(' ', "").contains("GpuPreference=1;");
    }
    let data: Vec<u16> = "GpuPreference=1;".encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, KEY, &name, REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32) }
        .is_ok()
}
