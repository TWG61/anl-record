//! Global hotkeys. Windows: a low-level keyboard hook. Linux: key grabs on X11 (also inside
//! X11 games on Wayland) and the desktop's global shortcuts on Wayland.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleRecord = 1,
    TogglePause = 2,
    SaveClip = 3,
    ToggleMuteMic = 4,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 4] =
        [HotkeyAction::ToggleRecord, HotkeyAction::TogglePause, HotkeyAction::SaveClip, HotkeyAction::ToggleMuteMic];

    /// Stable name, also used for the command-line switches (`--toggle-record`, ...).
    pub fn id(self) -> &'static str {
        match self {
            HotkeyAction::ToggleRecord => "toggle_record",
            HotkeyAction::TogglePause => "toggle_pause",
            HotkeyAction::SaveClip => "save_clip",
            HotkeyAction::ToggleMuteMic => "toggle_mic",
        }
    }

    /// The action a command-line switch like `--save-clip` asks for.
    pub fn from_switch(arg: &str) -> Option<Self> {
        let name = arg.trim().trim_start_matches('-').replace('-', "_");
        Self::ALL.into_iter().find(|a| a.id() == name)
    }
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{parse_hotkey, HotkeyManager};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::HotkeyManager;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_switches() {
        assert_eq!(HotkeyAction::from_switch("--toggle-record"), Some(HotkeyAction::ToggleRecord));
        assert_eq!(HotkeyAction::from_switch("--save-clip"), Some(HotkeyAction::SaveClip));
        assert_eq!(HotkeyAction::from_switch("--toggle-mic"), Some(HotkeyAction::ToggleMuteMic));
        assert_eq!(HotkeyAction::from_switch("--toggle-pause"), Some(HotkeyAction::TogglePause));
        assert_eq!(HotkeyAction::from_switch("--tray"), None);
    }
}