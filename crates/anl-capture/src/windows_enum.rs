//! Active window enumeration with borderless live preview snapshots & app icons
//! (Alt+Tab / Discord-style Window Picker), plus foreground game detection.

use crate::window_capture::create_bgra_dib;
use serde::{Deserialize, Serialize};
use std::path::Path;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::*;

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdcblt: HDC, nflags: u32) -> i32;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub exe_name: String,
    pub width: u32,
    pub height: u32,
    /// `data:image/png;base64,...` borderless preview thumbnail (Alt+Tab card).
    pub thumbnail: Option<String>,
    /// `data:image/png;base64,...` transparent 32×32 app icon.
    pub icon: Option<String>,
}

fn process_exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn process_exe_name(pid: u32) -> Option<String> {
    let p = process_exe_path(pid)?;
    Path::new(&p)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(ToString::to_string)
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let r = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// List all visible, non-cloaked top-level windows with live borderless preview
/// thumbnails and transparent app icons for the Alt+Tab visual picker.
pub fn list_capturable_windows(with_previews: bool) -> Vec<WindowInfo> {
    struct RawWin {
        hwnd: HWND,
        title: String,
        exe_path: Option<String>,
        exe_name: String,
        width: u32,
        height: u32,
    }
    struct Ctx {
        self_pid: u32,
        list: Vec<RawWin>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return true.into();
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return true.into();
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return true.into();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let got = GetWindowTextW(hwnd, &mut buf);
        if got <= 0 {
            return true.into();
        }
        let title = String::from_utf16_lossy(&buf[..got as usize]).trim().to_string();
        if title.is_empty() || title == "Program Manager" || title == "Windows Input Experience" {
            return true.into();
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return true.into();
        }

        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return true.into();
        }
        let w = (rect.right - rect.left).max(0) as u32;
        let h = (rect.bottom - rect.top).max(0) as u32;
        if w < 120 || h < 70 {
            return true.into();
        }
        let exe_path = process_exe_path(pid);
        let exe_name = exe_path
            .as_deref()
            .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
            .unwrap_or("App")
            .to_string();

        ctx.list.push(RawWin { hwnd, title, exe_path, exe_name, width: w, height: h });
        true.into()
    }

    let mut ctx = Ctx {
        self_pid: unsafe { GetCurrentProcessId() },
        list: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }

    ctx.list
        .into_iter()
        .take(24)
        .map(|w| {
            let (thumbnail, icon) = if with_previews {
                (
                    capture_window_preview_png(w.hwnd, w.width, w.height),
                    extract_window_icon_png(w.hwnd, w.exe_path.as_deref()),
                )
            } else {
                (None, None)
            };
            WindowInfo {
                hwnd: w.hwnd.0 as isize,
                title: w.title,
                exe_name: w.exe_name,
                width: w.width,
                height: w.height,
                thumbnail,
                icon,
            }
        })
        .collect()
}

/// Extract the window's application icon as a crisp 32×32 transparent PNG data URI.
pub fn extract_window_icon_png(hwnd: HWND, exe_path: Option<&str>) -> Option<String> {
    unsafe {
        let mut owned = false;
        let mut hicon = HICON::default();

        // 1. Try WM_GETICON with short timeout so hung windows never block the UI.
        let mut res: usize = 0;
        if SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 40, Some(&mut res)).0 != 0 && res != 0 {
            hicon = HICON(res as *mut _);
        }
        if hicon.is_invalid() {
            let mut r2: usize = 0;
            if SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(ICON_SMALL2 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 40, Some(&mut r2)).0 != 0 && r2 != 0 {
                hicon = HICON(r2 as *mut _);
            }
        }
        if hicon.is_invalid() {
            let cls = GetClassLongPtrW(hwnd, GCLP_HICON);
            if cls != 0 {
                hicon = HICON(cls as *mut _);
            }
        }
        // 2. Fallback: shell file icon from the executable path.
        if hicon.is_invalid() {
            if let Some(p) = exe_path {
                let wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
                let mut shfi = SHFILEINFOW::default();
                let r = SHGetFileInfoW(
                    PCWSTR(wide.as_ptr()),
                    FILE_ATTRIBUTE_NORMAL,
                    Some(&mut shfi),
                    std::mem::size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_LARGEICON,
                );
                if r != 0 && !shfi.hIcon.is_invalid() {
                    hicon = shfi.hIcon;
                    owned = true;
                }
            }
        }
        if hicon.is_invalid() {
            return None;
        }

        const SZ: u32 = 32;
        let Ok((dc, dib, old, bits)) = create_bgra_dib(SZ, SZ) else {
            if owned {
                let _ = DestroyIcon(hicon);
            }
            return None;
        };
        std::ptr::write_bytes(bits, 0, (SZ * SZ * 4) as usize);
        let _ = DrawIconEx(dc, 0, 0, hicon, SZ as i32, SZ as i32, 0, None, DI_NORMAL);
        let bgra = std::slice::from_raw_parts(bits, (SZ * SZ * 4) as usize);
        let png = encode_bgra_png(bgra, SZ, SZ, true);

        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        if owned {
            let _ = DestroyIcon(hicon);
        }
        Some(format!("data:image/png;base64,{}", b64(&png)))
    }
}

/// Extract an exe's 32×32 icon by executable path (also used by the Audio Mixer!).
pub fn extract_exe_icon_png(exe_path: &str) -> Option<String> {
    extract_window_icon_png(HWND(std::ptr::null_mut()), Some(exe_path))
}

/// Capture a borderless downscaled preview snapshot of `hwnd` as a PNG data URI.
fn capture_window_preview_png(hwnd: HWND, src_w: u32, src_h: u32) -> Option<String> {
    let (dc, dib, old, bits) = create_bgra_dib(src_w, src_h).ok()?;
    let ok = unsafe { PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT) != 0 };
    if !ok {
        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(dc);
        }
        return None;
    }

    // Downscale cleanly to max 224×126 (keeps IPC payload compact & snappy).
    let max_w = 224u32;
    let max_h = 126u32;
    let scale = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64).min(1.0);
    let dw = ((src_w as f64 * scale).round() as u32).clamp(32, max_w);
    let dh = ((src_h as f64 * scale).round() as u32).clamp(24, max_h);

    let bgra = unsafe { std::slice::from_raw_parts(bits, (src_w * src_h * 4) as usize) };
    let mut small = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        let sy = ((y as u64 * src_h as u64) / dh as u64) as usize;
        for x in 0..dw {
            let sx = ((x as u64 * src_w as u64) / dw as u64) as usize;
            let si = (sy * src_w as usize + sx) * 4;
            let di = (y as usize * dw as usize + x as usize) * 4;
            small[di] = bgra[si];
            small[di + 1] = bgra[si + 1];
            small[di + 2] = bgra[si + 2];
            small[di + 3] = 255;
        }
    }

    unsafe {
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
    }
    let png = encode_bgra_png(&small, dw, dh, false);
    Some(format!("data:image/png;base64,{}", b64(&png)))
}

// ─────────────────────────── Zero-dep minimal PNG + Base64 ───────────────────────────

fn encode_bgra_png(bgra: &[u8], w: u32, h: u32, keep_alpha: bool) -> Vec<u8> {
    let bpp = if keep_alpha { 4 } else { 3 };
    let row_bytes = 1 + (w as usize) * bpp;
    let mut raw = Vec::with_capacity(row_bytes * h as usize);
    for y in 0..h as usize {
        raw.push(0); // PNG filter: None
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            raw.push(bgra[i + 2]); // R
            raw.push(bgra[i + 1]); // G
            raw.push(bgra[i]);     // B
            if keep_alpha {
                raw.push(bgra[i + 3]);
            }
        }
    }

    // Wrap raw scanlines in valid zlib (stored DEFLATE blocks + Adler32).
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut off = 0;
    while off < raw.len() {
        let len = (raw.len() - off).min(65535);
        let last = if off + len >= raw.len() { 1u8 } else { 0u8 };
        zlib.push(last);
        zlib.extend_from_slice(&(len as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[off..off + len]);
        off += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(if keep_alpha { 6 } else { 2 }); // RGBA or RGB
    ihdr.extend_from_slice(&[0, 0, 0]);
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    for &b in tag.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        s.push(T[((n >> 18) & 63) as usize] as char);
        s.push(T[((n >> 12) & 63) as usize] as char);
        s.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        s.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    s
}

// ─────────────────────────── Smart Game Detection ───────────────────────────

pub fn clean_game_name(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_end_matches("-Win64-Shipping")
        .trim_end_matches("-Win32-Shipping")
        .trim_end_matches("_x64")
        .trim_end_matches("64");
    let lower = trimmed.to_ascii_lowercase();
    let friendly = match lower.as_str() {
        "" | "explorer" | "applicationframehost" | "shellexperiencehost" | "searchhost"
        | "startmenuexperiencehost" | "anl-record" | "anl record" | "anl-bench" | "dwm" => "Desktop",
        "valorant" => "Valorant",
        "cs2" | "csgo" => "Counter-Strike 2",
        "league of legends" => "League of Legends",
        "fortniteclient" => "Fortnite",
        "r5apex" => "Apex Legends",
        "gta5" | "gtav" => "GTA V",
        "minecraft" | "javaw" => "Minecraft",
        "cyberpunk2077" => "Cyberpunk 2077",
        "eldenring" => "Elden Ring",
        "rocketleague" => "Rocket League",
        "overwatch" => "Overwatch 2",
        "chrome" | "msedge" | "firefox" | "brave" | "opera" => "Browser",
        _ => trimmed,
    };
    let clean: String = friendly
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        "Desktop".into()
    } else {
        clean.chars().take(48).collect()
    }
}

pub fn detect_foreground_game() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return "Desktop".into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return "Desktop".into();
        }
        if let Some(exe) = process_exe_name(pid) {
            return clean_game_name(&exe);
        }
        "Desktop".into()
    }
}
