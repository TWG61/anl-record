//! Native translucent click-drag region selector overlay.
//!
//! Spans the entire virtual desktop, dims the background slightly, lets the
//! user drag an electric-cyan selection box with live W×H readout, and maps
//! the selection to the monitor that contains its center.

use anl_core::{Error, Result};
use anl_gpu::enumerate_outputs;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PickedRegion {
    pub monitor: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
struct PickerState {
    dragging: bool,
    start: POINT,
    curr: POINT,
    confirmed: Option<RECT>,
    cancelled: bool,
}

thread_local! {
    static STATE: RefCell<PickerState> = RefCell::new(PickerState::default());
}

fn normalized_rect(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.dragging = true;
                st.start = POINT { x, y };
                st.curr = POINT { x, y };
            });
            SetCapture(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let is_drag = STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.dragging {
                    st.curr = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    true
                } else {
                    false
                }
            });
            if is_drag {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let done = STATE.with(|s| {
                let mut st = s.borrow_mut();
                if !st.dragging {
                    return false;
                }
                st.dragging = false;
                let r = normalized_rect(st.start, st.curr);
                if (r.right - r.left) >= 64 && (r.bottom - r.top) >= 64 {
                    st.confirmed = Some(r);
                    true
                } else {
                    false
                }
            });
            if done {
                PostQuitMessage(0);
            } else {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            STATE.with(|s| s.borrow_mut().cancelled = true);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                STATE.with(|s| s.borrow_mut().cancelled = true);
                PostQuitMessage(0);
            } else if vk == VK_RETURN.0 {
                let ok = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    let r = normalized_rect(st.start, st.curr);
                    if (r.right - r.left) >= 64 && (r.bottom - r.top) >= 64 {
                        st.confirmed = Some(r);
                        true
                    } else {
                        false
                    }
                });
                if ok {
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);

            // Double-buffer in memory DC so drag redraw has zero flicker.
            let mem = CreateCompatibleDC(Some(hdc));
            let bmp = CreateCompatibleBitmap(hdc, client.right, client.bottom);
            let old_bmp = SelectObject(mem, bmp.into());

            let bg = CreateSolidBrush(COLORREF(0x00140F0D));
            FillRect(mem, &client, bg);
            let _ = DeleteObject(bg.into());

            let (dragging, r) = STATE.with(|s| {
                let st = s.borrow();
                (st.dragging, normalized_rect(st.start, st.curr))
            });

            SetBkMode(mem, TRANSPARENT);
            SetTextColor(mem, COLORREF(0x00F1EAE8));
            let hint = anl_core::i18n::tr(anl_core::i18n::Text::PickRegion);
            let mut hint_w: Vec<u16> = hint.encode_utf16().collect();
            let mut banner = RECT { left: 0, top: 28, right: client.right, bottom: 72 };
            let _ = DrawTextW(mem, &mut hint_w, &mut banner, DT_CENTER | DT_SINGLELINE);

            if dragging && (r.right - r.left) > 4 && (r.bottom - r.top) > 4 {
                // Slightly brighter fill inside selection + crisp electric cyan border.
                let fill = CreateSolidBrush(COLORREF(0x002B241E));
                FillRect(mem, &r, fill);
                let _ = DeleteObject(fill.into());

                let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00EED322)); // #22D3EE in BGR
                let old_pen = SelectObject(mem, pen.into());
                let null_brush = GetStockObject(NULL_BRUSH);
                let old_br = SelectObject(mem, null_brush);
                let _ = Rectangle(mem, r.left, r.top, r.right, r.bottom);
                SelectObject(mem, old_pen);
                SelectObject(mem, old_br);
                let _ = DeleteObject(pen.into());

                let label = format!("{} × {}", (r.right - r.left) & !1, (r.bottom - r.top) & !1);
                let mut lw: Vec<u16> = label.encode_utf16().collect();
                let mut lrect = RECT {
                    left: r.left,
                    top: (r.top - 26).max(4),
                    right: r.left + 160,
                    bottom: (r.top - 4).max(26),
                };
                SetTextColor(mem, COLORREF(0x00EED322));
                let _ = DrawTextW(mem, &mut lw, &mut lrect, DT_LEFT | DT_SINGLELINE);
            }

            let _ = BitBlt(hdc, 0, 0, client.right, client.bottom, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old_bmp);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Show the fullscreen translucent region picker on a dedicated UI thread and
/// wait until the user finishes dragging or cancels.
pub fn pick_region() -> Result<Option<PickedRegion>> {
    let outputs = enumerate_outputs()?;
    if outputs.is_empty() {
        return Err(Error::msg(anl_core::i18n::tr(anl_core::i18n::Text::NoMonitor)));
    }

    let handle = std::thread::Builder::new()
        .name("anl-region-picker".into())
        .spawn(move || -> Result<Option<(i32, i32, RECT)>> {
            STATE.with(|s| *s.borrow_mut() = PickerState::default());
            unsafe {
                let hinst = GetModuleHandleW(None).map_err(|e| Error::Win(format!("GetModuleHandleW: {e}")))?;
                let cls = w!("AnLRegionPickerClass");
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinst.into(),
                    hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
                    lpszClassName: cls,
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);

                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
                let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                    cls,
                    PCWSTR::null(),
                    WS_POPUP | WS_VISIBLE,
                    vx,
                    vy,
                    vw,
                    vh,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
                .map_err(|e| Error::Win(format!("CreateWindowExW(region): {e}")))?;

                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 125, LWA_ALPHA);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(hwnd);

                let confirmed = STATE.with(|s| {
                    let st = s.borrow();
                    if st.cancelled {
                        None
                    } else {
                        st.confirmed
                    }
                });
                Ok(confirmed.map(|r| (vx, vy, r)))
            }
        })
        .map_err(Error::Io)?;

    let picked = handle.join().map_err(|_| Error::msg("region picker panicked"))??;
    let Some((vx, vy, r)) = picked else {
        return Ok(None);
    };

    // Convert window-local rect to virtual-desktop coordinates and match its monitor.
    let abs_left = vx + r.left;
    let abs_top = vy + r.top;
    let abs_right = vx + r.right;
    let abs_bottom = vy + r.bottom;
    let cx = (abs_left + abs_right) / 2;
    let cy = (abs_top + abs_bottom) / 2;

    let (mon_idx, mon) = outputs
        .iter()
        .enumerate()
        .find(|(_, o)| {
            cx >= o.left && cx < o.left + o.width as i32 && cy >= o.top && cy < o.top + o.height as i32
        })
        .unwrap_or((0, &outputs[0]));

    let rel_x = (abs_left - mon.left).clamp(0, mon.width as i32 - 64);
    let rel_y = (abs_top - mon.top).clamp(0, mon.height as i32 - 64);
    let rel_r = (abs_right - mon.left).clamp(rel_x + 64, mon.width as i32);
    let rel_b = (abs_bottom - mon.top).clamp(rel_y + 64, mon.height as i32);
    let width = ((rel_r - rel_x) as u32 & !1).max(64);
    let height = ((rel_b - rel_y) as u32 & !1).max(64);

    Ok(Some(PickedRegion {
        monitor: mon_idx as u32,
        x: rel_x & !1,
        y: rel_y & !1,
        width,
        height,
    }))
}
