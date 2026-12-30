//! Linux desktop files: the small text files that tell a Linux desktop
//! about an app.
//!
//! The Linux tray app uses two of them:
//!   * the launcher, ~/.local/share/applications/flockbar.desktop, written
//!     by install.sh so Flockbar appears in the desktop's app list;
//!   * the autostart file, ~/.config/autostart/flockbar.desktop, written by
//!     the tray app's "Open at login" tick box so it starts when you log in.
//!
//! Both follow the freedesktop.org "Desktop Entry" format. Its `Exec=` line
//! (the program to run) has fiddly quoting rules, so they live here, in one
//! place, where they can be tested on any system. `flockbar uninstall` uses
//! the same code to check a file points at this install before deleting it.
//!
//! Everything here only builds text and paths; nothing runs a program.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The file name used for both the launcher and the autostart file.
pub const FILE_NAME: &str = "flockbar.desktop";

/// The icon's name, as desktops look it up in the icon theme folders
/// (install.sh puts it at ~/.local/share/icons/hicolor/512x512/apps/flockbar.png).
pub const ICON_NAME: &str = "flockbar";

/// The tray app's program name, installed next to `flockbar`.
pub const MENU_PROGRAM: &str = "flockbar-menu";

/// The value for an `Exec=` line that runs the program at `path`, quoted
/// the way the Desktop Entry spec asks, so a folder name with spaces or
/// odd characters still works. Returns None for a path that can't be
/// written safely (one containing a line break or other control
/// character).
///
/// The spec has two layers of escaping:
///   1. inside double quotes, `"`, `` ` ``, `$` and `\` need a `\` before them;
///   2. the whole line is then a "string" value, where every `\` is
///      itself written as `\\`.
///
/// So a `$` becomes `\\$` and a `\` becomes `\\\\`. A `%` (which would
/// otherwise start a "field code" like %f) is written `%%`.
pub fn exec_value(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            c if c.is_control() => return None,
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    Some(out)
}

/// The program an existing desktop file runs: the first word of its
/// `Exec=` line in the [Desktop Entry] section, with the quoting undone.
/// The reverse of exec_value (and it also reads simpler, unquoted lines).
/// None if there's no such line.
pub fn exec_program(contents: &str) -> Option<String> {
    let value = main_section(contents).find_map(|(k, v)| (k == "Exec").then_some(v))?;

    // Layer 2: undo the string escapes (\\ -> \, \s -> space, ...).
    let mut unescaped = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => unescaped.push(' '),
                Some('n') => unescaped.push('\n'),
                Some('t') => unescaped.push('\t'),
                Some('r') => unescaped.push('\r'),
                Some(other) => unescaped.push(other),
                None => unescaped.push('\\'),
            }
        } else {
            unescaped.push(c);
        }
    }

    // Layer 1: take the first argument, quoted or not.
    let mut program = String::new();
    let mut chars = unescaped.trim_start().chars().peekable();
    if chars.peek() == Some(&'"') {
        chars.next();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => program.extend(chars.next()),
                c => program.push(c),
            }
        }
    } else {
        program.extend(chars.take_while(|c| !c.is_whitespace()));
    }
    let program = program.replace("%%", "%");
    (!program.is_empty()).then_some(program)
}

/// The program's real path, given what Linux reports for a running
/// program. If the file was replaced while it ran (as install.sh does when
/// upgrading), Linux reports "<path> (deleted)"; the new copy is at <path>,
/// so that's the one to start at login.
pub fn without_deleted_suffix(path: &Path) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => PathBuf::from(s),
        None => path.to_path_buf(),
    }
}

/// Is an autostart file switched on? Desktops can switch one off without
/// deleting it, with `Hidden=true` or `X-GNOME-Autostart-enabled=false`.
pub fn autostart_enabled(contents: &str) -> bool {
    !main_section(contents).any(|(k, v)| {
        (k == "Hidden" && v == "true") || (k == "X-GNOME-Autostart-enabled" && v == "false")
    })
}

/// The whole autostart file that starts the program at `exe` at login.
/// None if the path can't be written safely (see exec_value).
pub fn autostart_entry(exe: &Path) -> Option<String> {
    Some(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Flockbar\n\
         Comment=Shows the AI coding agent sessions running on this computer\n\
         Exec={}\n\
         Icon={ICON_NAME}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_value(exe)?
    ))
}

/// The key=value lines of the [Desktop Entry] section (other sections,
/// such as extra actions, have their own Exec lines that don't count).
fn main_section(contents: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut in_main = false;
    contents.lines().filter_map(move |line| {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            return None;
        }
        if !in_main || line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        Some((k.trim(), v.trim()))
    })
}

/// Where per-user settings live: $XDG_CONFIG_HOME, or ~/.config. (The spec
/// says to ignore a relative or empty $XDG_CONFIG_HOME.)
pub fn config_home(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg_dir(xdg, home, ".config")
}

/// Where per-user app data lives: $XDG_DATA_HOME, or ~/.local/share.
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

/// ~/.config/autostart/flockbar.desktop (or under $XDG_CONFIG_HOME).
pub fn autostart_file() -> Option<PathBuf> {
    config_home(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|c| c.join("autostart").join(FILE_NAME))
}

/// ~/.local/share/applications/flockbar.desktop (or under $XDG_DATA_HOME),
/// where install.sh puts the launcher.
pub fn launcher_file() -> Option<PathBuf> {
    data_home(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
        .map(|d| d.join("applications").join(FILE_NAME))
}

/// ~/.local/share/icons/hicolor/512x512/apps/flockbar.png (or under
/// $XDG_DATA_HOME), where install.sh puts the icon.
pub fn icon_file() -> Option<PathBuf> {
    data_home(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME")).map(|d| {
        d.join("icons/hicolor/512x512/apps")
            .join(format!("{ICON_NAME}.png"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths_are_just_quoted() {
        assert_eq!(
            exec_value(Path::new("/home/sam/.local/bin/flockbar-menu")).unwrap(),
            r#""/home/sam/.local/bin/flockbar-menu""#
        );
        assert_eq!(
            exec_value(Path::new("/home/sam/My Apps/flockbar-menu")).unwrap(),
            r#""/home/sam/My Apps/flockbar-menu""#
        );
    }

    #[test]
    fn special_characters_are_escaped() {
        // From the spec: a literal $ is written \\$, a literal \ is \\\\.
        assert_eq!(
            exec_value(Path::new(r#"/a$b/c"d`e\f%g"#)).unwrap(),
            r#""/a\\$b/c\\"d\\`e\\\\f%%g""#
        );
        assert_eq!(exec_value(Path::new("/a\nb")), None);
    }

    #[test]
    fn quoting_round_trips() {
        for p in [
            "/home/sam/.local/bin/flockbar-menu",
            "/home/sam/My Apps/flockbar-menu",
            r#"/odd $ "dir" `x` \ 100%/flockbar-menu"#,
        ] {
            let file = autostart_entry(Path::new(p)).unwrap();
            assert_eq!(exec_program(&file).as_deref(), Some(p), "{file}");
        }
    }

    #[test]
    fn reads_simpler_exec_lines() {
        let f = "[Desktop Entry]\nName=X\nExec=/usr/bin/flockbar-menu --flag\n";
        assert_eq!(exec_program(f).as_deref(), Some("/usr/bin/flockbar-menu"));
        // Only the main section counts.
        let f = "[Desktop Action New]\nExec=/other\n[Desktop Entry]\nExec=\"/mine\"\n";
        assert_eq!(exec_program(f).as_deref(), Some("/mine"));
        assert_eq!(exec_program("[Desktop Entry]\nName=X\n"), None);
    }

    #[test]
    fn autostart_can_be_switched_off_in_the_file() {
        let on = autostart_entry(Path::new("/x/flockbar-menu")).unwrap();
        assert!(autostart_enabled(&on));
        assert!(!autostart_enabled(&format!("{on}Hidden=true\n")));
        assert!(!autostart_enabled(
            &on.replace("Autostart-enabled=true", "Autostart-enabled=false")
        ));
    }

    #[test]
    fn replaced_programs_point_at_the_new_copy() {
        assert_eq!(
            without_deleted_suffix(Path::new("/home/sam/.local/bin/flockbar-menu (deleted)")),
            Path::new("/home/sam/.local/bin/flockbar-menu")
        );
        assert_eq!(
            without_deleted_suffix(Path::new("/usr/bin/flockbar-menu")),
            Path::new("/usr/bin/flockbar-menu")
        );
    }

    // XDG folders are a Linux idea, and the test uses Unix-style paths
    // ("/cfg" isn't a full path on Windows, which needs a drive letter).
    #[cfg(unix)]
    #[test]
    fn xdg_folders() {
        let home = Some(OsString::from("/home/sam"));
        assert_eq!(
            config_home(None, home.clone()),
            Some(PathBuf::from("/home/sam/.config"))
        );
        assert_eq!(
            config_home(Some("/cfg".into()), home.clone()),
            Some(PathBuf::from("/cfg"))
        );
        // A relative or empty setting is ignored, as the spec says.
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
