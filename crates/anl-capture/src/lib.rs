//! Screen, window and region capture sources, window lists for the picker, and
//! foreground game detection (Windows: DXGI / Windows.Graphics.Capture; Linux: the
//! desktop portal with PipeWire, or the X server).

mod names;
mod png;
pub use names::clean_game_name;

#[cfg(windows)]
pub mod dxgi;
#[cfg(windows)]
pub mod region_picker;
#[cfg(windows)]
pub mod synthetic;
#[cfg(windows)]
pub mod window_capture;
#[cfg(windows)]
pub mod windows_enum;

#[cfg(windows)]
pub use dxgi::DxgiCapture;
#[cfg(windows)]
pub use region_picker::pick_region;
#[cfg(windows)]
pub use synthetic::SyntheticCapture;
#[cfg(windows)]
pub use window_capture::BorderlessWindowCapture;
#[cfg(windows)]
pub use windows_enum::{detect_foreground_game, extract_exe_icon_png, list_capturable_windows, WindowInfo};

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::{
    compositing, detect_foreground_game, fullscreen_active, list_capturable_windows, monitors, session, windows_picked_by_system,
    screenshot, MonitorInfo, ScreenSource, Session, WindowInfo,
};

use serde::{Deserialize, Serialize};

/// Windows lists the windows in the app; nothing is picked in a dialog of the system.
#[cfg(windows)]
pub fn windows_picked_by_system() -> bool {
    false
}

/// A part of a monitor the user dragged out.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PickedRegion {
    pub monitor: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    NewFrame,
    NoChange,
    Lost,
}