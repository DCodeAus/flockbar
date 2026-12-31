//! Where Flockbar keeps its own files, on every system, worked out in one
//! place (the menu app, `flockbar today`, `flockbar doctor` and uninstall
//! all ask here, so they can't drift apart):
//!
//!   macOS    ~/Library/Application Support/Flockbar/  settings, lock
//!            and timeline/ all together
//!   Windows  %APPDATA%\Flockbar\settings.json; the lock and timeline\
//!            in %LOCALAPPDATA%\Flockbar\
//!   Linux    $XDG_CONFIG_HOME/flockbar/ (else ~/.config/flockbar/) for
//!            the settings and lock; $XDG_DATA_HOME/flockbar/timeline/
//!            (else ~/.local/share/flockbar/timeline/)
//!
//! On Windows the settings roam with the user (APPDATA) but the lock and
//! the timeline stay on this computer (LOCALAPPDATA). Don't merge them:
//! existing settings would be left behind.
//!
//! Each rule is a pure function of the system's name and the environment
//! values it needs (`Env`), so every system's answer is tested on any
//! computer. The short wrappers read this computer's real environment.
//! (Claude Code's own status folder is in sessions.rs: it isn't ours.)

use std::ffi::OsString;
use std::path::PathBuf;

/// The environment values that decide where the files go. Values that are
/// set but empty count as unset.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub home: Option<OsString>,
    pub app_data: Option<OsString>,
    pub local_app_data: Option<OsString>,
    pub xdg_config_home: Option<OsString>,
    pub xdg_data_home: Option<OsString>,
}

impl Env {
    /// This computer's values.
    pub fn current() -> Env {
        Env {
            home: std::env::var_os("HOME"),
            app_data: std::env::var_os("APPDATA"),
            local_app_data: std::env::var_os("LOCALAPPDATA"),
            xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
            xdg_data_home: std::env::var_os("XDG_DATA_HOME"),
        }
    }
}

/// The settings file name, also used for its temporary copy while saving.
pub const SETTINGS_FILE: &str = "settings.json";
/// The menu app's single-instance lock file name.
pub const LOCK_FILE: &str = "running.lock";

fn nonempty(v: &Option<OsString>) -> Option<PathBuf> {
    v.as_ref().filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Where per-user settings live on Linux and other Unix systems:
/// $XDG_CONFIG_HOME, or ~/.config. (The spec says to ignore a relative or
/// empty $XDG_CONFIG_HOME.)
pub fn config_home(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg_dir(xdg, home, ".config")
}

/// Where per-user app data lives on Linux and other Unix systems:
/// $XDG_DATA_HOME, or ~/.local/share.
pub fn data_home(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg_dir(xdg, home, ".local/share")
}

fn xdg_dir(xdg: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    match xdg.map(PathBuf::from) {
        Some(p) if p.is_absolute() => Some(p),
        _ => home
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join(fallback)),
    }
}

/// macOS keeps everything in one folder.
fn mac_dir(env: &Env) -> Option<PathBuf> {
    nonempty(&env.home).map(|h| h.join("Library/Application Support/Flockbar"))
}

/// Linux and the rest keep settings and the lock in the config folder.
fn unix_config_dir(env: &Env) -> Option<PathBuf> {
    config_home(env.xdg_config_home.clone(), env.home.clone()).map(|c| c.join("flockbar"))
}

/// The menu app's settings file on the system named `os`
/// (`std::env::consts::OS`).
pub fn settings_file_for(os: &str, env: &Env) -> Option<PathBuf> {
    let dir = match os {
        "macos" => mac_dir(env),
        "windows" => nonempty(&env.app_data).map(|a| a.join("Flockbar")),
        _ => unix_config_dir(env),
    };
    dir.map(|d| d.join(SETTINGS_FILE))
}

/// The menu app's single-instance lock file on the system named `os`.
pub fn lock_file_for(os: &str, env: &Env) -> Option<PathBuf> {
    let dir = match os {
        "macos" => mac_dir(env),
        "windows" => nonempty(&env.local_app_data).map(|a| a.join("Flockbar")),
        _ => unix_config_dir(env),
    };
    dir.map(|d| d.join(LOCK_FILE))
}

/// The optional timeline's folder on the system named `os`.
pub fn timeline_dir_for(os: &str, env: &Env) -> Option<PathBuf> {
    match os {
        "macos" => mac_dir(env).map(|d| d.join("timeline")),
        "windows" => nonempty(&env.local_app_data).map(|a| a.join("Flockbar").join("timeline")),
        _ => data_home(env.xdg_data_home.clone(), env.home.clone())
            .map(|d| d.join("flockbar").join("timeline")),
    }
}

/// The settings file on this computer (None without a home folder).
pub fn settings_file() -> Option<PathBuf> {
    settings_file_for(std::env::consts::OS, &Env::current())
}

/// The lock file on this computer (None without a home folder).
pub fn lock_file() -> Option<PathBuf> {
    lock_file_for(std::env::consts::OS, &Env::current())
}

/// The timeline folder on this computer (None without a home folder).
pub fn timeline_dir() -> Option<PathBuf> {
    timeline_dir_for(std::env::consts::OS, &Env::current())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn s(v: &str) -> Option<OsString> {
        Some(OsString::from(v))
    }

    fn windows_env() -> Env {
        Env {
            home: s("C:/Users/sam"),
            app_data: s(r"C:\Users\sam\AppData\Roaming"),
            local_app_data: s(r"C:\Users\sam\AppData\Local"),
            ..Default::default()
        }
    }

    // The Windows rules only join folder names onto the values given, so
    // they're checked on every system.
    #[test]
    fn windows_settings_roam_but_lock_and_timeline_stay_local() {
        let env = windows_env();
        let roaming = Path::new(r"C:\Users\sam\AppData\Roaming").join("Flockbar");
        let local = Path::new(r"C:\Users\sam\AppData\Local").join("Flockbar");
        assert_eq!(
            settings_file_for("windows", &env).unwrap(),
            roaming.join("settings.json")
        );
        assert_eq!(
            lock_file_for("windows", &env).unwrap(),
            local.join("running.lock")
        );
        assert_eq!(
            timeline_dir_for("windows", &env).unwrap(),
            local.join("timeline")
        );
    }

    #[test]
    fn windows_without_its_folders_has_nowhere() {
        // HOME alone doesn't count on Windows, and empty values are unset.
        let env = Env {
            home: s("C:/Users/sam"),
            app_data: s(""),
            ..Default::default()
        };
        assert_eq!(settings_file_for("windows", &env), None);
        assert_eq!(lock_file_for("windows", &env), None);
        assert_eq!(timeline_dir_for("windows", &env), None);
    }

    #[test]
    fn no_home_folder_means_nowhere() {
        for os in ["macos", "linux"] {
            for home in [None, s("")] {
                let env = Env {
                    home,
                    ..Default::default()
                };
                assert_eq!(settings_file_for(os, &env), None, "{os}");
                assert_eq!(lock_file_for(os, &env), None, "{os}");
                assert_eq!(timeline_dir_for(os, &env), None, "{os}");
            }
        }
    }

    // The macOS and Linux rules use Unix-style paths ("/home/sam"), which
    // aren't full paths on Windows, so they're checked on Unix only.
    #[cfg(unix)]
    #[test]
    fn macos_keeps_everything_in_application_support() {
        let env = Env {
            home: s("/Users/sam"),
            xdg_config_home: s("/ignored"),
            ..Default::default()
        };
        let dir = Path::new("/Users/sam/Library/Application Support/Flockbar");
        assert_eq!(
            settings_file_for("macos", &env).unwrap(),
            dir.join("settings.json")
        );
        assert_eq!(
            lock_file_for("macos", &env).unwrap(),
            dir.join("running.lock")
        );
        assert_eq!(
            timeline_dir_for("macos", &env).unwrap(),
            dir.join("timeline")
        );
    }

    #[cfg(unix)]
    #[test]
    fn linux_follows_the_xdg_folders() {
        let home = Env {
            home: s("/home/sam"),
            ..Default::default()
        };
        assert_eq!(
            settings_file_for("linux", &home).unwrap(),
            Path::new("/home/sam/.config/flockbar/settings.json")
        );
        assert_eq!(
            lock_file_for("linux", &home).unwrap(),
            Path::new("/home/sam/.config/flockbar/running.lock")
        );
        assert_eq!(
            timeline_dir_for("linux", &home).unwrap(),
            Path::new("/home/sam/.local/share/flockbar/timeline")
        );
        let xdg = Env {
            xdg_config_home: s("/cfg"),
            xdg_data_home: s("/data"),
            ..home.clone()
        };
        assert_eq!(
            settings_file_for("freebsd", &xdg).unwrap(),
            Path::new("/cfg/flockbar/settings.json")
        );
        assert_eq!(
            lock_file_for("linux", &xdg).unwrap(),
            Path::new("/cfg/flockbar/running.lock")
        );
        assert_eq!(
            timeline_dir_for("linux", &xdg).unwrap(),
            Path::new("/data/flockbar/timeline")
        );
        // A relative XDG folder is ignored, as the spec says.
        let relative = Env {
            xdg_config_home: s("rel"),
            xdg_data_home: s("rel"),
            ..home
        };
        assert_eq!(
            settings_file_for("linux", &relative).unwrap(),
            Path::new("/home/sam/.config/flockbar/settings.json")
        );
        assert_eq!(
            timeline_dir_for("linux", &relative).unwrap(),
            Path::new("/home/sam/.local/share/flockbar/timeline")
        );
    }

    #[cfg(unix)]
    #[test]
    fn xdg_base_folders() {
        let home = Some(OsString::from("/home/sam"));
        assert_eq!(
            config_home(None, home.clone()),
            Some(PathBuf::from("/home/sam/.config"))
        );
        assert_eq!(
            config_home(Some("/cfg".into()), home.clone()),
            Some(PathBuf::from("/cfg"))
        );
        assert_eq!(
            config_home(Some("rel".into()), home.clone()),
            Some(PathBuf::from("/home/sam/.config"))
        );
        assert_eq!(
            data_home(Some("".into()), home),
            Some(PathBuf::from("/home/sam/.local/share"))
        );
        assert_eq!(data_home(None, None), None);
    }
}
