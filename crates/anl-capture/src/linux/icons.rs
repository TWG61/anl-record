//! App icons from the installed icon themes (`hicolor`, pixmaps, Flatpak exports), as data
//! URLs the window can show directly. Looked up once per name.

use crate::png::b64;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

fn icon_dirs() -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        bases.push(home.join(".local/share"));
        bases.push(home.join(".local/share/flatpak/exports/share"));
    }
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    bases.extend(data.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    for d in ["/usr/local/share", "/usr/share", "/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"] {
        bases.push(PathBuf::from(d));
    }
    bases.dedup();
    let mut dirs = Vec::new();
    for b in &bases {
        for size in ["32x32", "48x48", "64x64", "128x128", "256x256", "24x24", "scalable"] {
            dirs.push(b.join("icons/hicolor").join(size).join("apps"));
        }
    }
    for b in &bases {
        dirs.push(b.join("pixmaps"));
    }
    dirs
}

fn find(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') || name.contains("..") {
        return None;
    }
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    for dir in DIRS.get_or_init(icon_dirs) {
        for (ext, mime) in [("png", "image/png"), ("svg", "image/svg+xml")] {
            let path = dir.join(format!("{name}.{ext}"));
            if let Ok(bytes) = std::fs::read(&path) {
                // A huge picture is not worth sending to the window for a 32-pixel icon.
                if !bytes.is_empty() && bytes.len() < 512 * 1024 {
                    return Some(format!("data:{mime};base64,{}", b64(&bytes)));
                }
            }
        }
    }
    None
}

/// The first of `names` (icon names or program names) that has an installed icon.
pub fn icon_data_url(names: &[&str]) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    for raw in names {
        let name = raw.trim().to_ascii_lowercase();
        let name = name.trim_end_matches(".exe").trim_end_matches(".desktop");
        if name.is_empty() {
            continue;
        }
        if let Some(hit) = cache.lock().unwrap().get(name) {
            if hit.is_some() {
                return hit.clone();
            }
            continue;
        }
        let found = find(name).or_else(|| find(raw.trim()));
        cache.lock().unwrap().insert(name.to_string(), found.clone());
        if found.is_some() {
            return found;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_names_are_not_looked_up() {
        assert!(find("").is_none());
        assert!(find("../etc/passwd").is_none());
        assert!(icon_data_url(&["", "  "]).is_none());
    }
}
