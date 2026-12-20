//! Dynamic colored System Tray icon & menu for AnL Record.

use anl_core::i18n::{tr, Text};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

pub const TRAY_ID: &str = "anl-tray";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMood {
    Idle,
    Recording,
    Paused,
    Replay,
}

/// Generate a crisp 32×32 RGBA tray icon matching the current engine state.
pub fn make_icon(mood: TrayMood) -> Image<'static> {
    const N: u32 = 32;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let (r1, g1, b1, r2, g2, b2) = match mood {
        TrayMood::Idle => (0x22u8, 0xD3u8, 0xEEu8, 0x8Bu8, 0x5Cu8, 0xF6u8),      // cyan → violet
        TrayMood::Recording => (0xF4u8, 0x3Fu8, 0x5Eu8, 0xFBu8, 0x71u8, 0x85u8), // pulsing crimson
        TrayMood::Paused => (0xFBu8, 0xBFu8, 0x24u8, 0xF5u8, 0x9Eu8, 0x0Bu8),    // amber
        TrayMood::Replay => (0x22u8, 0xD3u8, 0xEEu8, 0x38u8, 0xBDu8, 0xF8u8),    // electric cyan
    };
    let c = (N as f32 - 1.0) * 0.5;
    for y in 0..N {
        for x in 0..N {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let t = ((x + y) as f32 / (2.0 * N as f32)).clamp(0.0, 1.0);
            let ar = (r1 as f32 * (1.0 - t) + r2 as f32 * t) as u8;
            let ag = (g1 as f32 * (1.0 - t) + g2 as f32 * t) as u8;
            let ab = (b1 as f32 * (1.0 - t) + b2 as f32 * t) as u8;

            let idx = ((y * N + x) * 4) as usize;
            if dist <= 15.0 {
                // Dark base disk (#0D0F14)
                let edge_a = ((15.0 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                let on_ring = (10.5..=13.4).contains(&dist);
                let on_dot = dist <= 6.2;
                let (pr, pg, pb) = if on_ring || on_dot {
                    (ar, ag, ab)
                } else {
                    (0x0D, 0x0F, 0x14)
                };
                rgba[idx] = pr;
                rgba[idx + 1] = pg;
                rgba[idx + 2] = pb;
                rgba[idx + 3] = edge_a;
            }
        }
    }
    Image::new_owned(rgba, N, N)
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let item = |id: &str, text: Text| MenuItem::with_id(app, id, tr(text), true, None::<&str>);
    Menu::with_items(
        app,
        &[
            &item("show", Text::MenuShow)?,
            &PredefinedMenuItem::separator(app)?,
            &item("toggle_record", Text::MenuRecord)?,
            &item("toggle_pause", Text::MenuPause)?,
            &item("save_clip", Text::MenuClip)?,
            &item("toggle_mic", Text::MenuMic)?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", Text::MenuQuit)?,
        ],
    )
}

/// Builds the menu again after the language was changed.
pub fn translate_tray(app: &AppHandle) {
    if let (Some(tray), Ok(m)) = (app.tray_by_id(TRAY_ID), menu(app)) {
        let _ = tray.set_menu(Some(m));
    }
}

pub fn setup_tray<F>(app: &AppHandle, on_cmd: F) -> tauri::Result<()>
where
    F: Fn(&AppHandle, &str) + Send + Sync + 'static,
{
    let on_cmd = std::sync::Arc::new(on_cmd);
    let on_click = on_cmd.clone();

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(make_icon(TrayMood::Idle))
        .tooltip(tr(Text::TrayReady))
        .menu(&menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| {
            on_cmd(app, ev.id.as_ref());
        })
        .on_tray_icon_event(move |tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                on_click(tray.app_handle(), "show");
            }
        })
        .build(app)?;
    Ok(())
}

pub fn update_tray(app: &AppHandle, mood: TrayMood, tooltip: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_icon(Some(make_icon(mood)));
        let _ = tray.set_tooltip(Some(tooltip));
    }
}
