//! Settings remembered between launches (the tick boxes in the menu's
//! Settings submenu), in a small JSON file:
//!   macOS    ~/Library/Application Support/Flockbar/settings.json
//!   Windows  %APPDATA%\Flockbar\settings.json
//!   Linux    ~/.config/flockbar/settings.json

use flockbar::menu_layout::Options;
use serde::Serialize;
use std::path::PathBuf;

// Saved with serde; read back one setting at a time by `parse` below, so
// a setting that's missing (an older file) or has the wrong type (a file
// edited by hand) takes its value from `Default` without losing the rest.
// A new setting needs a line in `parse` too (the round-trip test checks).
#[derive(Serialize)]
pub struct Settings {
    /// Send a notification when an agent finishes and waits for you. This
    /// is the switch for all of Flockbar's notifications: with it off, a
    /// "couldn't jump" message shows at the top of the menu instead.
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

/// Settings from the file's text. Each setting is taken on its own: one
/// that's missing or isn't true/false gets its default, and the others are
/// kept. Text that isn't a JSON object at all gives the defaults. A file
/// someone edited by hand in Windows Notepad may start with a byte order
/// mark, which is skipped (the same way `flockbar doctor` reads it).
fn parse(text: &str) -> Settings {
    let d = Settings::default();
    let Ok(serde_json::Value::Object(map)) =
        serde_json::from_str::<serde_json::Value>(flockbar::text::strip_bom(text))
    else {
        return d;
    };
    let flag = |key: &str, default: bool| {
        map.get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default)
    };
    Settings {
        notify_waiting: flag("notify_waiting", d.notify_waiting),
        show_cpu_gpu: flag("show_cpu_gpu", d.show_cpu_gpu),
        show_details: flag("show_details", d.show_details),
        timeline: flag("timeline", d.timeline),
    }
}

/// Save the settings. Written to a temporary file in the same folder,
/// flushed to the disk, and then renamed over the old one, so a crash or
/// power cut mid-save leaves either the old file or the new one, never a
/// half-written or empty one. A failure only means they won't be
/// remembered.
pub fn save(s: &Settings) {
    let Some(p) = path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(text) = serde_json::to_string_pretty(s) else {
        return;
    };
    let tmp = p.with_extension("json.tmp");
    if write_synced(&tmp, text.as_bytes()).is_ok() {
        if std::fs::rename(&tmp, &p).is_ok() {
            sync_folder(&p);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Make the rename in `save` itself stick. On macOS and Linux a rename is
/// a change to the folder, and until the folder is written to the disk a
/// power cut can bring back the old file. Flushing the folder fixes that.
/// (Windows has no way to open a folder like this; there the rename is
/// left to Windows.) Errors are ignored: the new file is already in
/// place, this only makes it last through a power cut.
fn sync_folder(file: &std::path::Path) {
    #[cfg(unix)]
    if let Some(dir) = file.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = file;
}

/// Write `bytes` to `file` and wait until they're on the disk (sync_all),
/// so the rename in `save` can't land before the contents do.
fn write_synced(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(file)?;
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_files_still_load() {
        // Written before the menu settings existed.
        let s = parse(r#"{ "notify_waiting": false }"#);
        assert!(!s.notify_waiting);
        assert!(s.show_cpu_gpu);
        assert!(!s.show_details);
        let s = parse("{}");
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

    #[test]
    fn one_bad_setting_keeps_the_others() {
        // "show_details" has the wrong type: only it falls back.
        let s = parse(
            r#"{ "notify_waiting": false, "show_cpu_gpu": false,
                 "show_details": "yes", "timeline": true }"#,
        );
        assert!(!s.notify_waiting && !s.show_cpu_gpu && s.timeline);
        assert!(!s.show_details);
        // null, numbers and unknown settings are no trouble either.
        let s = parse(r#"{ "notify_waiting": null, "show_cpu_gpu": 0, "extra": [1] }"#);
        assert!(s.notify_waiting && s.show_cpu_gpu);
        // JSON that isn't an object: the defaults.
        let s = parse("[false]");
        assert!(s.notify_waiting && s.show_cpu_gpu && !s.show_details && !s.timeline);
    }

    #[test]
    fn every_setting_survives_a_save() {
        // Each one the opposite of its default, so a setting missing from
        // `parse` would come back wrong.
        let d = Settings::default();
        let changed = Settings {
            notify_waiting: !d.notify_waiting,
            show_cpu_gpu: !d.show_cpu_gpu,
            show_details: !d.show_details,
            timeline: !d.timeline,
        };
        let back = parse(&serde_json::to_string_pretty(&changed).unwrap());
        assert_eq!(
            serde_json::to_value(&back).unwrap(),
            serde_json::to_value(&changed).unwrap()
        );
    }

    #[test]
    fn written_files_read_back() {
        let dir = std::env::temp_dir().join(format!("flockbar-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json.tmp");
        write_synced(&file, b"{ \"timeline\": true }").unwrap();
        assert!(parse(&std::fs::read_to_string(&file).unwrap()).timeline);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
