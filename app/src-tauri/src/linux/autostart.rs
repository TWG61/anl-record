//! "Open when the computer starts": a desktop entry in the user's autostart folder
//! (~/.config/autostart), which every desktop reads at login and lists in its own settings.

use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// Passed at login: wait in the tray without opening the window.
pub const QUIET_ARG: &str = "--tray";

const FILE: &str = "anl-record.desktop";

fn entry() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("autostart").join(FILE))
}

/// The program to start: the AppImage file itself when run from one (its inside is a
/// temporary folder that is gone after the app ends).
fn program() -> std::io::Result<PathBuf> {
    match std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
        Some(p) => Ok(p),
        None => std::env::current_exe(),
    }
}

/// Quoted for the Exec line of a desktop entry. The quoting escapes " ` $ and \ with a
/// backslash, and the line itself, being a string value, escapes every backslash again.
fn quoted(p: &Path) -> String {
    let mut s = String::from("\"");
    for c in p.display().to_string().chars() {
        match c {
            '"' | '`' | '$' => {
                s.push_str("\\\\");
                s.push(c);
            }
            '\\' => s.push_str("\\\\\\\\"),
            '%' => s.push_str("%%"),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

fn contents(name: &str, program: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={} {QUIET_ARG}\nIcon=anl-record\nTerminal=false\nX-GNOME-Autostart-enabled=true\nX-GNOME-Autostart-Delay=3\n",
        quoted(program)
    )
}

/// The program an entry starts, unquoted.
fn started_program(text: &str) -> Option<PathBuf> {
    let exec = text.lines().find_map(|l| l.strip_prefix("Exec="))?.trim().replace("\\\\", "\\");
    let first = match exec.strip_prefix('"') {
        Some(rest) => {
            let mut out = String::new();
            let mut chars = rest.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => out.extend(chars.next()),
                    c => out.push(c),
                }
            }
            out
        }
        None => exec.split_whitespace().next()?.to_string(),
    };
    Some(PathBuf::from(first.replace("%%", "%")))
}

/// Turned off in the desktop's startup settings (the file stays, marked hidden or disabled).
fn turned_off(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.replace(' ', "");
        l.eq_ignore_ascii_case("Hidden=true") || l.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
    })
}

pub fn enabled(_app: &AppHandle) -> bool {
    entry().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|t| !turned_off(&t))
}

fn write() -> Result<(), String> {
    let path = entry().ok_or("HOME is not set")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let program = program().map_err(|e| e.to_string())?;
    std::fs::write(&path, contents("AnL Record", &program)).map_err(|e| e.to_string())
}

pub fn set(_app: &AppHandle, on: bool) -> Result<(), String> {
    if on {
        return write();
    }
    match entry().map(std::fs::remove_file) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// The app was moved (or a new AppImage replaced the old one): an entry that points to a
/// file that is gone would never start it again.
pub fn repair(_app: &AppHandle) {
    let Some(text) = entry().and_then(|p| std::fs::read_to_string(p).ok()) else { return };
    let gone = started_program(&text).is_none_or(|p| !p.exists());
    let moved = program().is_ok_and(|now| started_program(&text).is_some_and(|p| p != now));
    if (gone || moved) && !turned_off(&text) {
        if let Err(e) = write() {
            log::warn!("startup entry could not be corrected: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_line_round_trips() {
        for p in ["/opt/AnL Record/anl-record", "/home/a/İndirilenler/AnL_Record_0.6.0_amd64.AppImage", "/tmp/a\"b$c%d\\e"] {
            let text = contents("AnL Record", Path::new(p));
            assert!(text.contains("--tray"), "{text}");
            assert_eq!(started_program(&text).as_deref(), Some(Path::new(p)), "{text}");
        }
        assert_eq!(started_program("Exec=/usr/bin/anl-record --tray").as_deref(), Some(Path::new("/usr/bin/anl-record")));
    }

    #[test]
    fn switched_off_entries_are_seen() {
        assert!(turned_off("[Desktop Entry]\nHidden=true\n"));
        assert!(turned_off("X-GNOME-Autostart-enabled = false"));
        assert!(!turned_off(&contents("AnL Record", Path::new("/usr/bin/anl-record"))));
    }
}
