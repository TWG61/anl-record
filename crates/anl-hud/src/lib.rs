//! Clean, non-intrusive transient notifications (2.5 s auto-dismissing popup
//! excluded from capture via `WDA_EXCLUDEFROMCAPTURE`, click-through, NO
//! persistent on-screen recording icon!) + optional synthesized subtle sound cues.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const TOAST_W: i32 = 296;
const TOAST_H: i32 = 58;
/// Height when the second text needs two lines (long error messages).
const TOAST_H_TALL: i32 = 72;
const MARGIN: i32 = 18;
const WM_SHOW_TOAST: u32 = WM_APP + 21;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    Start,
    Stop,
    Pause,
    Clip,
    Mark,
    MicMuted,
    MicUnmuted,
    Ready,
    Info,
}

#[derive(Debug, Clone)]
struct ToastPayload {
    title: String,
    subtitle: String,
    kind: NotifyKind,
    expires: Instant,
}

static ACTIVE_TOAST: Mutex<Option<ToastPayload>> = Mutex::new(None);
/// Keep last sound WAV buffer alive while PlaySoundW(SND_ASYNC) plays it.
static LAST_WAV: Mutex<Option<Vec<u8>>> = Mutex::new(None);

pub struct Notifier {
    hwnd: isize,
    enabled: Arc<std::sync::atomic::AtomicBool>,
    sound_enabled: Arc<std::sync::atomic::AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Notifier {
    pub fn start(enabled: bool, sound_enabled: bool) -> Self {
        let enabled = Arc::new(std::sync::atomic::AtomicBool::new(enabled));
        let sound_enabled = Arc::new(std::sync::atomic::AtomicBool::new(sound_enabled));
        let (tx, rx) = std::sync::mpsc::channel::<isize>();

        let join = std::thread::Builder::new()
            .name("anl-notifier".into())
            .spawn(move || unsafe {
                let Ok(hinst) = GetModuleHandleW(None) else {
                    let _ = tx.send(0);
                    return;
                };
                let cls = w!("AnLTransientToastClass");
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(toast_wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: cls,
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);

                let (x, y) = bottom_right_xy(TOAST_H);
                let Ok(hwnd) = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    cls,
                    PCWSTR::null(),
                    WS_POPUP,
                    x,
                    y,
                    TOAST_W,
                    TOAST_H,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                ) else {
                    let _ = tx.send(0);
                    return;
                };

                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 236, LWA_ALPHA);
                // Strictly invisible in recordings!
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                let _ = SetTimer(Some(hwnd), 1, 200, None);

                let _ = tx.send(hwnd.0 as isize);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = KillTimer(Some(hwnd), 1);
                let _ = DestroyWindow(hwnd);
            })
            .ok();

        let hwnd = rx.recv().unwrap_or(0);
        Self { hwnd, enabled, sound_enabled, join }
    }

    pub fn configure(&self, show_notifications: bool, play_sounds: bool) {
        self.enabled.store(show_notifications, std::sync::atomic::Ordering::Relaxed);
        self.sound_enabled.store(play_sounds, std::sync::atomic::Ordering::Relaxed);
    }

    /// Show a clean 2.4-second notification popup (auto-dismissed, never persistent)
    /// and play a subtle synthesized cue if enabled.
    pub fn notify(&self, kind: NotifyKind, title: impl Into<String>, subtitle: impl Into<String>) {
        if self.sound_enabled.load(std::sync::atomic::Ordering::Relaxed) {
            play_chime(kind);
        }
        if !self.enabled.load(std::sync::atomic::Ordering::Relaxed) || self.hwnd == 0 {
            return;
        }
        *ACTIVE_TOAST.lock().unwrap() = Some(ToastPayload {
            title: title.into(),
            subtitle: subtitle.into(),
            kind,
            expires: Instant::now() + Duration::from_millis(2400),
        });
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_SHOW_TOAST, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn bottom_right_xy(height: i32) -> (i32, i32) {
    unsafe {
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if work.right <= work.left {
            work.right = GetSystemMetrics(SM_CXSCREEN);
            work.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        (work.right - TOAST_W - MARGIN, work.bottom - height - MARGIN)
    }
}

unsafe fn subtitle_font() -> HFONT {
    CreateFontW(
        13, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
        (VARIABLE_PITCH.0 | FF_SWISS.0) as u32, w!("Segoe UI"),
    )
}

/// True if the text is wider than one line of the popup.
unsafe fn needs_two_lines(hwnd: HWND, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let dc = GetDC(Some(hwnd));
    let font = subtitle_font();
    let old = SelectObject(dc, font.into());
    let mut w: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT::default();
    let _ = DrawTextW(dc, &mut w, &mut r, DT_LEFT | DT_SINGLELINE | DT_CALCRECT);
    SelectObject(dc, old);
    let _ = DeleteObject(font.into());
    ReleaseDC(Some(hwnd), dc);
    r.right > TOAST_W - 14 - 24
}

unsafe extern "system" fn toast_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SHOW_TOAST => {
            let text = ACTIVE_TOAST.lock().unwrap().as_ref().map(|t| t.subtitle.clone()).unwrap_or_default();
            let tall = needs_two_lines(hwnd, &text);
            if tall {
                // A longer text needs more time to read.
                if let Some(t) = ACTIVE_TOAST.lock().unwrap().as_mut() {
                    t.expires = Instant::now() + Duration::from_millis(5000);
                }
            }
            let h = if tall { TOAST_H_TALL } else { TOAST_H };
            // The window owns the region from here on.
            let _ = SetWindowRgn(hwnd, Some(CreateRoundRectRgn(0, 0, TOAST_W + 1, h + 1, 16, 16)), false);
            let (x, y) = bottom_right_xy(h);
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, TOAST_W, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_TIMER => {
            let expired = {
                let mut g = ACTIVE_TOAST.lock().unwrap();
                match g.as_ref() {
                    Some(t) if Instant::now() >= t.expires => {
                        *g = None;
                        true
                    }
                    None => true,
                    _ => false,
                }
            };
            if expired {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_toast(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_toast(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let payload = ACTIVE_TOAST.lock().unwrap().clone();
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let height = client.bottom.max(TOAST_H);

    let mem = CreateCompatibleDC(Some(hdc));
    let bmp = CreateCompatibleBitmap(hdc, TOAST_W, height);
    let old_bmp = SelectObject(mem, bmp.into());

    // Dark obsidian glass (#0D0F14 -> BGR 0x140F0D)
    let bg = CreateSolidBrush(COLORREF(0x0017120F));
    let full = RECT { left: 0, top: 0, right: TOAST_W, bottom: height };
    FillRect(mem, &full, bg);
    let _ = DeleteObject(bg.into());

    if let Some(p) = payload {
        let accent = match p.kind {
            NotifyKind::Start => COLORREF(0x005E3FF4),      // crimson #F43F5E
            NotifyKind::Stop => COLORREF(0x00EED322),       // cyan #22D3EE
            NotifyKind::Pause => COLORREF(0x0024BFFB),      // amber #FBBF24
            NotifyKind::Clip => COLORREF(0x00F65C8B),       // violet #8B5CF6
            NotifyKind::Mark => COLORREF(0x005E3FF4),       // crimson
            NotifyKind::MicMuted => COLORREF(0x005E3FF4),   // crimson
            NotifyKind::MicUnmuted => COLORREF(0x0081B910), // emerald #10B981
            NotifyKind::Ready | NotifyKind::Info => COLORREF(0x00EED322),
        };

        // Subtle outer border
        let border_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00342E28));
        let op = SelectObject(mem, border_pen.into());
        let ob = SelectObject(mem, GetStockObject(NULL_BRUSH));
        let _ = RoundRect(mem, 0, 0, TOAST_W, height, 16, 16);
        SelectObject(mem, op);
        SelectObject(mem, ob);
        let _ = DeleteObject(border_pen.into());

        // Left vertical accent pill
        let bar_br = CreateSolidBrush(accent);
        let bar_rect = RECT { left: 10, top: 12, right: 14, bottom: height - 12 };
        FillRect(mem, &bar_rect, bar_br);
        let _ = DeleteObject(bar_br.into());

        SetBkMode(mem, TRANSPARENT);
        let f_title = CreateFontW(
            16, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            (VARIABLE_PITCH.0 | FF_SWISS.0) as u32, w!("Segoe UI"),
        );
        let f_sub = subtitle_font();

        let of = SelectObject(mem, f_title.into());
        SetTextColor(mem, COLORREF(0x00F1EAE8));
        let mut wt: Vec<u16> = p.title.encode_utf16().collect();
        let mut rt = RECT { left: 24, top: 10, right: TOAST_W - 14, bottom: 32 };
        let _ = DrawTextW(mem, &mut wt, &mut rt, DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS);

        SelectObject(mem, f_sub.into());
        SetTextColor(mem, COLORREF(0x00A69486));
        let mut ws: Vec<u16> = p.subtitle.encode_utf16().collect();
        let mut rs = RECT { left: 24, top: 32, right: TOAST_W - 14, bottom: height - 6 };
        let lines = if height > TOAST_H { DT_WORDBREAK | DT_EDITCONTROL } else { DT_SINGLELINE };
        let _ = DrawTextW(mem, &mut ws, &mut rs, DT_LEFT | lines | DT_END_ELLIPSIS);

        SelectObject(mem, of);
        let _ = DeleteObject(f_title.into());
        let _ = DeleteObject(f_sub.into());
    }

    let _ = BitBlt(hdc, 0, 0, TOAST_W, height, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, old_bmp);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(mem);
    let _ = EndPaint(hwnd, &ps);
}

/// Synthesize a gentle, non-intrusive 16-bit PCM WAV chime in memory and play via WinMM.
fn play_chime(kind: NotifyKind) {
    let notes: &[(f32, u32)] = match kind {
        NotifyKind::Start => &[(587.3, 65), (880.0, 95)],       // soft rising D5 -> A5
        NotifyKind::Stop => &[(784.0, 65), (523.2, 100)],       // soft falling G5 -> C5
        NotifyKind::Clip => &[(659.2, 55), (987.8, 55), (1318.5, 110)], // crisp triad
        NotifyKind::Pause => &[(622.2, 70)],
        NotifyKind::MicMuted => &[(440.0, 55), (330.0, 75)],    // low muted pip
        NotifyKind::MicUnmuted => &[(392.0, 55), (587.3, 75)],  // bright unmute pip
        NotifyKind::Info => &[(660.0, 60)],
        // Silent: a mark is set in the middle of a recording and the sound would end up in the
        // video; "ready" appears by itself at every start of the computer.
        NotifyKind::Mark | NotifyKind::Ready => return,
    };
    let wav = build_wav(notes);
    let mut slot = LAST_WAV.lock().unwrap();
    *slot = Some(wav);
    if let Some(buf) = slot.as_ref() {
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(buf.as_ptr() as *const u16),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
}

fn build_wav(notes: &[(f32, u32)]) -> Vec<u8> {
    const SR: u32 = 22_050;
    let total_samples: usize = notes.iter().map(|&(_, ms)| (SR as usize * ms as usize) / 1000).sum();
    let data_bytes = (total_samples * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SR.to_le_bytes());
    wav.extend_from_slice(&(SR * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    let volume = 0.14f32; // subtle, pleasant, never startling
    for &(freq, ms) in notes {
        let n = (SR as usize * ms as usize) / 1000;
        let fade = (n / 5).max(1) as f32;
        for i in 0..n {
            let t = i as f32 / SR as f32;
            let env = (i as f32 / fade).min(1.0) * (((n - 1 - i) as f32) / fade).min(1.0);
            let s = (2.0 * std::f32::consts::PI * freq * t).sin() * env * volume;
            let sample = (s * 32767.0) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav
}
