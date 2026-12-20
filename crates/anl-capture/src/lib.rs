//! Screen, borderless background window, and region capture sources plus
//! Alt+Tab visual window previewing and foreground game detection.

pub mod dxgi;
pub mod region_picker;
pub mod synthetic;
pub mod window_capture;
pub mod windows_enum;

pub use dxgi::DxgiCapture;
pub use region_picker::{pick_region, PickedRegion};
pub use synthetic::SyntheticCapture;
pub use window_capture::BorderlessWindowCapture;
pub use windows_enum::{detect_foreground_game, extract_exe_icon_png, list_capturable_windows, WindowInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    NewFrame,
    NoChange,
    Lost,
}
