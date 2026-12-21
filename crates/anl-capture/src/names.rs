//! Folder names for recordings, made from a game's program or window name.

pub fn clean_game_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_suffix(".exe")
        .or_else(|| trimmed.strip_suffix(".EXE"))
        .unwrap_or(trimmed);
    let trimmed = trimmed
        .trim_end_matches("-Win64-Shipping")
        .trim_end_matches("-Win32-Shipping")
        .trim_end_matches("-Linux-Shipping")
        .trim_end_matches(".x86_64")
        .trim_end_matches("_x64")
        .trim_end_matches("64");
    let lower = trimmed.to_ascii_lowercase();
    let friendly = match lower.as_str() {
        "" | "explorer" | "applicationframehost" | "shellexperiencehost" | "searchhost"
        | "startmenuexperiencehost" | "anl-record" | "anl record" | "anl-bench" | "dwm" => "Desktop",
        // Linux desktops and file managers.
        "gnome-shell" | "plasmashell" | "kwin_wayland" | "kwin_x11" | "nautilus" | "dolphin" | "nemo"
        | "thunar" | "caja" | "xfdesktop" | "cinnamon" | "muffin" | "mutter" | "xfwm4" | "xwayland" => "Desktop",
        "valorant" => "Valorant",
        "cs2" | "csgo" | "csgo_linux" => "Counter-Strike 2",
        "league of legends" => "League of Legends",
        "fortniteclient" => "Fortnite",
        "r5apex" | "r5apex_dx12" => "Apex Legends",
        "gta5" | "gtav" | "gta5_enhanced" => "GTA V",
        "minecraft" | "javaw" | "java" => "Minecraft",
        "cyberpunk2077" => "Cyberpunk 2077",
        "eldenring" => "Elden Ring",
        "rocketleague" => "Rocket League",
        "overwatch" => "Overwatch 2",
        "dota2" => "Dota 2",
        "robloxplayerbeta" | "sober" => "Roblox",
        "chrome" | "msedge" | "firefox" | "brave" | "opera" | "chromium" | "google-chrome" | "firefox-bin" => "Browser",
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

#[cfg(test)]
mod tests {
    use super::clean_game_name;

    #[test]
    fn known_names_and_linux_programs() {
        assert_eq!(clean_game_name("GTA5.exe"), "GTA V");
        assert_eq!(clean_game_name("cs2"), "Counter-Strike 2");
        assert_eq!(clean_game_name("gnome-shell"), "Desktop");
        assert_eq!(clean_game_name("Hades-Win64-Shipping"), "Hades");
        assert_eq!(clean_game_name("a/b:c"), "a_b_c");
        assert_eq!(clean_game_name("   "), "Desktop");
    }
}
