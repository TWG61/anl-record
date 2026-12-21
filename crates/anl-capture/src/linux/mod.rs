//! Linux capture. Wayland desktops show the screen to apps only through the desktop portal
//! (with PipeWire); on X11 the screen is read from the X server directly, which needs no
//! permission dialog and less copying.

mod icons;
mod pod;
mod portal;
mod pw;
mod x11;

pub use icons::icon_data_url;
pub use x11::{compositing, detect_foreground_game, fullscreen_active, list_capturable_windows, monitors, process_name, screenshot, MonitorInfo, WindowInfo};

use crate::Poll;
use anl_core::i18n::{tr, Text};
use anl_core::{CaptureMode, CpuFrame, Error, Result};
use portal::{Kind, PortalCapture};
use std::time::Duration;
use x11::X11Capture;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Wayland,
    X11,
    None,
}

/// The kind of desktop session the app runs in. `ANL_CAPTURE=portal|x11` overrides it.
pub fn session() -> Session {
    match std::env::var("ANL_CAPTURE").as_deref() {
        Ok("portal") => return Session::Wayland,
        Ok("x11") => return Session::X11,
        _ => {}
    }
    let kind = std::env::var("XDG_SESSION_TYPE").unwrap_or_default().to_ascii_lowercase();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let x = std::env::var_os("DISPLAY").is_some();
    match kind.as_str() {
        "x11" if x => Session::X11,
        "wayland" => Session::Wayland,
        _ if wayland => Session::Wayland,
        _ if x => Session::X11,
        _ => Session::None,
    }
}

/// True if picking a window happens in the desktop's own dialog (no list in the app).
pub fn windows_picked_by_system() -> bool {
    session() == Session::Wayland
}

enum Inner {
    X11(X11Capture),
    Portal(PortalCapture),
}

/// The screen, a region of it, or a window, as pictures in memory.
pub struct ScreenSource(Inner);

impl ScreenSource {
    pub fn open(mode: &CaptureMode, cursor: bool, fps: u32) -> Result<Self> {
        match session() {
            Session::None => Err(Error::msg(tr(Text::NoDisplay))),
            Session::Wayland => {
                let (kind, crop) = match mode {
                    CaptureMode::FullScreen { monitor } => (Kind::Monitor(*monitor), None),
                    CaptureMode::Region { monitor, x, y, width, height } => {
                        (Kind::Monitor(*monitor), Some(((*x).max(0) as u32, (*y).max(0) as u32, *width, *height)))
                    }
                    CaptureMode::Window { .. } => (Kind::Window, None),
                };
                let mut p = PortalCapture::open(kind, cursor, fps, crop)?;
                p.wait_first(Duration::from_secs(3))?;
                Ok(Self(Inner::Portal(p)))
            }
            Session::X11 => {
                let list = monitors();
                let pick = |m: u32| list.get(m as usize).or(list.first()).cloned();
                let cap = match mode {
                    CaptureMode::FullScreen { monitor } => {
                        let m = pick(*monitor).ok_or_else(|| Error::msg(tr(Text::NoMonitor)))?;
                        X11Capture::area(m.x, m.y, m.width, m.height, cursor)?
                    }
                    CaptureMode::Region { monitor, x, y, width, height } => {
                        let m = pick(*monitor).ok_or_else(|| Error::msg(tr(Text::NoMonitor)))?;
                        X11Capture::area(m.x + x, m.y + y, *width, *height, cursor)?
                    }
                    CaptureMode::Window { hwnd, .. } => X11Capture::window(*hwnd as u32, cursor)?,
                };
                Ok(Self(Inner::X11(cap)))
            }
        }
    }

    pub fn size(&self) -> (u32, u32) {
        match &self.0 {
            Inner::X11(c) => (c.width, c.height),
            Inner::Portal(c) => c.size(),
        }
    }

    pub fn has_frame(&self) -> bool {
        match &self.0 {
            Inner::X11(c) => c.has_frame,
            Inner::Portal(c) => c.has_frame(),
        }
    }

    pub fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        match &mut self.0 {
            Inner::X11(c) => c.poll(timeout_ms),
            Inner::Portal(c) => c.poll(timeout_ms),
        }
    }

    pub fn frame(&self) -> Option<CpuFrame<'_>> {
        match &self.0 {
            Inner::X11(c) => c.frame(),
            Inner::Portal(c) => c.frame(),
        }
    }

    /// "Portal" (the desktop's screen sharing) or "X11".
    pub fn kind(&self) -> &'static str {
        match &self.0 {
            Inner::X11(_) => "X11",
            Inner::Portal(_) => "Portal",
        }
    }
}
