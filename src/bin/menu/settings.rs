//! Settings remembered between launches (the tick boxes in the menu's
//! Settings submenu), in a small JSON file:
//!   macOS    ~/Library/Application Support/Flockbar/settings.json
//!   Windows  %APPDATA%\Flockbar\settings.json
//!   Linux    ~/.config/flockbar/settings.json

use flockbar::menu_layout::Options;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// `serde(default)`: a setting missing from the file (an older file, from
// before that setting existed) takes its value from `Default` below.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Send a notification when an agent finishes and waits for you.
    pub notify_waiting: bool,
    /// Show CPU and GPU next to the icon in the menu bar (otherwise only
    /// how many sessions are busy, and a low battery).
    pub show_cpu_gpu: bool,
    /// Show everything in the main menu (full session lines and machine
    /// readings) instead of in the Details submenu.
    pub show_details: bool,
    /// Keep a timeline of agent activity (see src/timeline.rs). Off unless
    /// you tick it; an older file without this setting loads with it off.
    pub timeline: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            notify_waiting: true,
            show_cpu_gpu: true,
            show_details: false,
            timeline: false,
        }
    }
}

impl Settings {
    /// The settings that change what the menu shows (see src/menu_layout.rs).
    pub fn menu_options(&self) -> Options {
        Options {
            cpu_gpu_in_title: self.show_cpu_gpu,
            details_in_menu: self.show_details,
        }
    }
}

fn path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/Flockbar"));
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Flockbar"));
    // Linux: $XDG_CONFIG_HOME if set, else ~/.config.
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = flockbar::desktop_entry::config_home(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|c| c.join("flockbar"));
    dir.map(|d| d.join("settings.json"))
}

/// The saved settings, or the defaults if there are none (or the file
/// can't be read).
pub fn load() -> Settings {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Settings from the file's text, or the defaults if it isn't valid. A
/// file someone edited by hand in Windows Notepad may start with a byte
/// order mark, which is skipped (the same way `flockbar doctor` reads it).
fn parse(text: &str) -> Settings {
    serde_json::from_str(flockbar::text::strip_bom(text)).unwrap_or_default()
}

/// Save the settings. Written to a temporary file and then renamed, so
/// a crash mid-save can never leave a half-written file. A failure only
/// means they won't be remembered.
pub fn save(s: &Settings) {
    if let Some(p) = path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(s) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_files_still_load() {
        // Written before the menu settings existed.
        let s: Settings = serde_json::from_str(r#"{ "notify_waiting": false }"#).unwrap();
        assert!(!s.notify_waiting);
        assert!(s.show_cpu_gpu);
        assert!(!s.show_details);
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.notify_waiting && s.show_cpu_gpu && !s.show_details);
    }

    #[test]
    fn the_timeline_is_off_unless_ticked() {
        assert!(!Settings::default().timeline);
        // A file from before the timeline existed: off.
        let s = parse(r#"{ "notify_waiting": true, "show_cpu_gpu": false, "show_details": true }"#);
        assert!(!s.timeline && s.show_details);
        // Saved with it on, read back on.
        let text = serde_json::to_string(&Settings {
            timeline: true,
            ..Settings::default()
        })
        .unwrap();
        assert!(parse(&text).timeline);
        assert!(!parse("not json").timeline);
    }

    #[test]
    fn a_file_saved_by_notepad_still_loads() {
        // Notepad's "UTF-8 with BOM" puts U+FEFF before the text.
        let s = parse("\u{feff}{ \"notify_waiting\": false, \"show_details\": true }");
        assert!(!s.notify_waiting && s.show_details);
        // Not JSON at all: the defaults.
        let s = parse("not json");
        assert!(s.notify_waiting && s.show_cpu_gpu && !s.show_details);
    }
}
