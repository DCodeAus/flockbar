//! `flockbar uninstall`: remove the program cleanly.
//!
//! macOS: deletes the flockbar file. That's all the installer added.
//!
//! Linux: deletes the flockbar file, and the tray app if install.sh put it
//! alongside: flockbar-menu, its app-list launcher
//! (~/.local/share/applications/flockbar.desktop), its icon, and its
//! "Open at login" autostart file (~/.config/autostart/flockbar.desktop).
//! The launcher and autostart file are only removed if they start the
//! flockbar-menu in this same folder, never another install's.
//!
//! Windows: a running program can't delete itself, so we start a small
//! hidden PowerShell helper that waits for us to exit, then deletes the
//! program (and the tray app, its Start menu shortcut, its startup entry and
//! the `flockbar:` link type for its notifications, if installed) and its
//! folder, takes that folder off your PATH, and
//! removes the entry from Settings > Apps > Installed apps.
//!
//! The optional timeline (see src/timeline.rs) belongs to the tray app, so
//! its files are deleted only when this uninstall also removes the tray app
//! (Linux and Windows, when it's installed beside flockbar), and then only
//! files named like its day files, and the folder only if nothing else is
//! left in it. Otherwise (on macOS the menu bar app is a separate app) it
//! just says where the timeline is.
//!
//! It never touches Claude Code or its ~/.claude folder.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

/// A path for a message, cleaned of control characters (see text.rs) so
/// an odd folder name can't play tricks on the terminal.
fn shown(p: &Path) -> String {
    flockbar::text::safe_text(&p.to_string_lossy()).into_owned()
}

/// Run the uninstall. Returns the exit code: 0 when removed, 1 when not.
pub fn run(yes: bool) -> i32 {
    let exe = match std::env::current_exe().and_then(|p| p.canonicalize()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Couldn't work out where flockbar is installed: {e}");
            return 1;
        }
    };

    // Some installs are owned by another tool. Deleting the file behind
    // that tool's back would leave it confused, so point to the right
    // command instead.
    if let Some(advice) = managed_elsewhere(&exe) {
        eprintln!("{advice}");
        // Those installs are removed some other way, which won't know about
        // the timeline, so say where it is.
        if let Some(dir) = flockbar::timeline::dir().filter(|d| d.is_dir()) {
            eprintln!(
                "The menu bar app's timeline is in {}. Choose Clear timeline in its \
                 Settings first, or delete that folder.",
                shown(&dir)
            );
        }
        return 1;
    }

    if !yes && !confirm(&exe) {
        println!("Nothing removed.");
        return 1;
    }

    remove(&exe)
}

/// Is this copy managed by Homebrew, cargo, part of the Mac app, or is it
/// a development build?
///
/// `exe` is the real (link-free) location, so a `flockbar` command that
/// Homebrew's cask links into /opt/homebrew/bin shows up here as the file
/// inside Flockbar.app.
fn managed_elsewhere(exe: &Path) -> Option<String> {
    let s = exe.to_string_lossy().replace('\\', "/");
    // Inside an app bundle (Flockbar.app/Contents/MacOS/flockbar, from the
    // .dmg or `brew install --cask`). Deleting one file from the bundle
    // would break the app's signature and leave the app half there, so the
    // whole app has to go instead. Checked first: a cask's command line
    // link points here too.
    if s.contains(".app/Contents/") || s.contains("/Caskroom/") {
        return Some(
            "This copy is part of the Flockbar app. Remove the whole app instead:\n  \
             brew uninstall --cask flockbar   (if you installed it with Homebrew)\n  \
             or quit Flockbar and drag Flockbar.app from Applications to the Bin."
                .into(),
        );
    }
    if s.contains("/Cellar/") || s.contains("/homebrew/") || s.contains("/linuxbrew/") {
        return Some(
            "This copy was installed with Homebrew. Remove it with:\n  brew uninstall flockbar"
                .into(),
        );
    }
    if s.contains("/.cargo/bin/") {
        return Some(
            "This copy was installed with cargo. Remove it with:\n  cargo uninstall flockbar"
                .into(),
        );
    }
    if s.contains("/target/release/") || s.contains("/target/debug/") || s.contains("/deps/") {
        return Some(
            "This is a development build inside a project folder, not an installed copy.\n\
             Delete it with `cargo clean` in that project instead."
                .into(),
        );
    }
    None
}

/// The optional timeline: delete its files (only ours, see
/// timeline::clear) when the tray app that records it is going too
/// (`with_tray`); otherwise just say where it is, if there is one.
fn tidy_timeline(with_tray: bool) {
    let Some(dir) = flockbar::timeline::dir().filter(|d| d.is_dir()) else {
        return;
    };
    if with_tray {
        let n = flockbar::timeline::clear(&dir);
        if n > 0 {
            println!("Removed the timeline ({n} day files) in {}", shown(&dir));
        }
    } else {
        println!(
            "The menu bar / tray app's timeline is still in {}. Choose Clear timeline \
             in its Settings, or delete that folder.",
            shown(&dir)
        );
    }
}

/// Ask "are you sure?". Without a person at the keyboard to answer, play
/// safe and say no; scripts can pass --yes.
fn confirm(exe: &Path) -> bool {
    if !std::io::stdin().is_terminal() {
        eprintln!("Not removing without confirmation. Run `flockbar uninstall --yes` to skip the question.");
        return false;
    }
    print!("Remove {}? [y/N] ", shown(exe));
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(unix)]
fn remove(exe: &Path) -> i32 {
    // Linux: work out which tray app files belong to this install before
    // deleting anything (the checks look at flockbar-menu itself).
    #[cfg(target_os = "linux")]
    let extras = exe
        .parent()
        .map(|dir| {
            tray_leftovers(
                dir,
                flockbar::desktop_entry::autostart_file(),
                flockbar::desktop_entry::launcher_file(),
                flockbar::desktop_entry::icon_file(),
            )
        })
        .unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let extras: Vec<std::path::PathBuf> = Vec::new();

    // On macOS and Linux a running program's file can be deleted; the
    // program keeps running until it exits.
    match std::fs::remove_file(exe) {
        Ok(()) => {
            println!("Removed {}", shown(exe));
            for path in &extras {
                // A leftover that can't be removed is reported but doesn't
                // count as a failed uninstall: the program itself is gone.
                match std::fs::remove_file(path) {
                    Ok(()) => println!("Removed {}", shown(path)),
                    Err(e) => eprintln!("Couldn't remove {}: {e}", shown(path)),
                }
            }
            if extras
                .iter()
                .any(|p| p.file_name() == Some(flockbar::desktop_entry::MENU_PROGRAM.as_ref()))
            {
                println!("If the tray app is still running, choose Quit in its menu.");
            }
            tidy_timeline(
                extras
                    .iter()
                    .any(|p| p.file_name() == Some(flockbar::desktop_entry::MENU_PROGRAM.as_ref())),
            );
            println!("flockbar is uninstalled. (Claude Code itself was not touched.)");
            0
        }
        Err(e) => {
            eprintln!("Couldn't remove {}: {e}", shown(exe));
            1
        }
    }
}

#[cfg(windows)]
fn remove(exe: &Path) -> i32 {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // canonicalize() on Windows gives "\\?\C:\..." paths, which some older
    // PowerShell commands (Test-Path among them) don't recognise. Hand the
    // helper ordinary "C:\..." paths instead.
    let exe = plain_path(exe);
    let dir: std::path::PathBuf = exe.parent().map(Path::to_path_buf).unwrap_or_default();

    // The helper gets the paths through environment variables, not pasted
    // into the script text, so an unusual folder name can't break it.
    // It only removes the folder (and its PATH entry) if nothing else is
    // left in it, and only removes the Installed apps entry if that entry
    // points at this same folder.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
Wait-Process -Id ([int]$env:CS_PID) -Timeout 30
# Plain paths (no \\?\ prefix), which every PowerShell command understands.
$dir = ($env:CS_DIR -replace '^\\\\\?\\', '').TrimEnd('\')
$exe = $env:CS_EXE -replace '^\\\\\?\\', ''
# The tray app, if it was installed alongside: close it, then delete it
# (retrying for a few seconds, as Windows releases the file a moment after
# the program exits).
$tray = Join-Path $dir 'flockbar-menu.exe'
if (Test-Path -LiteralPath $tray) {
    Get-Process -Name 'flockbar-menu' | Where-Object { $_.Path -eq $tray } | ForEach-Object { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
    for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath $tray); $i++) {
        Remove-Item -LiteralPath $tray -Force
        if (Test-Path -LiteralPath $tray) { Start-Sleep -Milliseconds 250 }
    }
}
# Its Start menu shortcut and "start at sign-in" entry go too (even if the
# tray app was already deleted by hand), but only if they point at this
# copy, never another install's.
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Flockbar.lnk'
if (Test-Path -LiteralPath $lnk) {
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk).TargetPath
    if ($target -eq $tray) { Remove-Item -LiteralPath $lnk -Force }
}
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$run = (Get-ItemProperty -Path $runKey -Name 'Flockbar').Flockbar
if ($run -and $run.Trim([char]34) -eq $tray) { Remove-ItemProperty -Path $runKey -Name 'Flockbar' }
# The flockbar: link type and notification identity that make its
# notifications clickable, again only if the link opens this copy.
$scheme = 'HKCU:\Software\Classes\flockbar'
$openKey = "$scheme\shell\open\command"
if (Test-Path -LiteralPath $openKey) {
    $open = (Get-Item -LiteralPath $openKey).GetValue('')
    if ($open -and $open.StartsWith('"' + $tray + '"', [StringComparison]::OrdinalIgnoreCase)) {
        Remove-Item -LiteralPath $scheme -Recurse -Force
        Remove-Item -LiteralPath 'HKCU:\Software\Classes\AppUserModelId\DCodeAus.Flockbar' -Recurse -Force
    }
}
Remove-Item -LiteralPath $exe -Force
# The folder, and its PATH entry, only once nothing else is left in it.
if (-not (Get-ChildItem -LiteralPath $dir -Force)) {
    Remove-Item -LiteralPath $dir -Force
    $old = [Environment]::GetEnvironmentVariable('Path', 'User')
    $new = ($old -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $dir) }) -join ';'
    if ($new -ne $old) { [Environment]::SetEnvironmentVariable('Path', $new, 'User') }
}
# The Installed apps entry only once the folder is really gone (so a
# half-finished uninstall can still be finished from Settings).
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\flockbar'
$loc = (Get-ItemProperty -LiteralPath $key).InstallLocation
if ($loc -and ($loc.TrimEnd('\') -eq $dir) -and -not (Test-Path -LiteralPath $dir)) {
    Remove-Item -LiteralPath $key -Recurse -Force
}
"#;

    // The timeline is only data, so it can go now, from here (only if the
    // tray app it belongs to is being removed too).
    tidy_timeline(dir.join("flockbar-menu.exe").is_file());

    let spawned = std::process::Command::new(flockbar::procs::system_tool("powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            // The script goes in encoded (see encode_powershell), so no
            // character in it can be mangled by Windows' command-line
            // quoting on the way.
            "-EncodedCommand",
            &flockbar::procs::encode_powershell(SCRIPT),
        ])
        .env("CS_PID", std::process::id().to_string())
        .env("CS_EXE", &exe)
        .env("CS_DIR", &dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();

    match spawned {
        Ok(_) => {
            println!("Removing {} ...", shown(&exe));
            println!("flockbar will be gone in a moment, including its PATH entry and its");
            println!("Installed apps entry. Open a new terminal afterwards. (Claude Code itself was not touched.)");
            0
        }
        Err(e) => {
            eprintln!("Couldn't start the uninstall helper: {e}");
            eprintln!("Delete this folder by hand instead: {}", shown(&dir));
            1
        }
    }
}

/// Linux: the tray app files that belong to the install in `dir` (the
/// folder holding flockbar), given where the autostart file, launcher and
/// icon would be. Built on every system so it can be tested anywhere.
///   * flockbar-menu, if it's in `dir`;
///   * the autostart file and launcher, only if they start that
///     flockbar-menu (not some other copy);
///   * the icon, only if the launcher was this install's too.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn tray_leftovers(
    dir: &Path,
    autostart: Option<std::path::PathBuf>,
    launcher: Option<std::path::PathBuf>,
    icon: Option<std::path::PathBuf>,
) -> Vec<std::path::PathBuf> {
    use flockbar::desktop_entry::{exec_program, MENU_PROGRAM};
    let menu = dir.join(MENU_PROGRAM);
    // Compare real locations, so a launcher written with a path that
    // goes through a link (as install.sh may) still counts as this one.
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let points_here = |file: &Path| {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| exec_program(&text))
            .is_some_and(|prog| real(Path::new(&prog)) == real(&menu))
    };

    let mut found = Vec::new();
    if menu.is_file() {
        found.push(menu.clone());
    }
    if let Some(f) = autostart.filter(|f| points_here(f)) {
        found.push(f);
    }
    if let Some(f) = launcher.filter(|f| points_here(f)) {
        found.push(f);
        if let Some(i) = icon.filter(|i| i.is_file()) {
            found.push(i);
        }
    }
    found
}

/// "\\?\C:\Users\x" -> "C:\Users\x". Leaves other paths (and the
/// "\\?\UNC\" network form) as they are.
#[cfg_attr(not(windows), allow(dead_code))]
fn plain_path(p: &Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => std::path::PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn verbatim_paths_become_plain() {
        use std::path::Path;
        assert_eq!(
            super::plain_path(Path::new(r"\\?\D:\a\bin\flockbar.exe")),
            Path::new(r"D:\a\bin\flockbar.exe")
        );
        assert_eq!(
            super::plain_path(Path::new(r"C:\Tools\flockbar.exe")),
            Path::new(r"C:\Tools\flockbar.exe")
        );
        assert_eq!(
            super::plain_path(Path::new(r"\\?\UNC\server\share\x")),
            Path::new(r"\\?\UNC\server\share\x")
        );
    }

    use super::*;

    #[test]
    fn tray_leftovers_only_this_install() {
        use flockbar::desktop_entry::autostart_entry;
        let root = std::env::temp_dir().join(format!("fb-uninstall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("my bin");
        let other = root.join("other");
        let data = root.join("data");
        for d in [&bin, &other, &data] {
            std::fs::create_dir_all(d).unwrap();
        }
        let menu = bin.join("flockbar-menu");
        std::fs::write(&menu, "").unwrap();
        let autostart = data.join("autostart.desktop");
        let launcher = data.join("launcher.desktop");
        let icon = data.join("flockbar.png");
        std::fs::write(&icon, "").unwrap();

        // Both files start this install's tray app: everything goes.
        std::fs::write(&autostart, autostart_entry(&menu).unwrap()).unwrap();
        std::fs::write(&launcher, autostart_entry(&menu).unwrap()).unwrap();
        let found = tray_leftovers(
            &bin,
            Some(autostart.clone()),
            Some(launcher.clone()),
            Some(icon.clone()),
        );
        assert_eq!(
            found,
            vec![
                menu.clone(),
                autostart.clone(),
                launcher.clone(),
                icon.clone()
            ]
        );

        // They start another copy: only this folder's tray app goes.
        let theirs = autostart_entry(&other.join("flockbar-menu")).unwrap();
        std::fs::write(&autostart, &theirs).unwrap();
        std::fs::write(&launcher, &theirs).unwrap();
        let found = tray_leftovers(&bin, Some(autostart), Some(launcher), Some(icon.clone()));
        assert_eq!(found, vec![menu.clone()]);

        // No tray app here and no files at all: nothing.
        let found = tray_leftovers(&other, None, Some(data.join("missing")), Some(icon));
        assert!(found.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn spots_other_installers() {
        assert!(managed_elsewhere(Path::new(
            "/opt/homebrew/Cellar/flockbar/0.1.0/bin/flockbar"
        ))
        .is_some());
        assert!(managed_elsewhere(Path::new("/home/sam/.cargo/bin/flockbar")).is_some());
        assert!(
            managed_elsewhere(Path::new("/home/sam/code/flockbar/target/release/flockbar"))
                .is_some()
        );
        assert!(managed_elsewhere(Path::new(
            r"C:\Users\sam\code\cs\target\release\flockbar.exe"
        ))
        .is_some());
        assert!(managed_elsewhere(Path::new("/home/sam/.local/bin/flockbar")).is_none());
        assert!(managed_elsewhere(Path::new("/usr/local/bin/flockbar")).is_none());
        assert!(managed_elsewhere(Path::new(
            r"C:\Users\sam\AppData\Local\Programs\flockbar\flockbar.exe"
        ))
        .is_none());
    }

    #[test]
    fn spots_the_mac_app() {
        // The .dmg or cask copy: the command line tool lives inside the app.
        for p in [
            "/Applications/Flockbar.app/Contents/MacOS/flockbar",
            "/Users/sam/Applications/Flockbar.app/Contents/MacOS/flockbar",
            "/opt/homebrew/Caskroom/flockbar/0.1.1/Flockbar.app/Contents/MacOS/flockbar",
            "/usr/local/Caskroom/flockbar/0.1.1/flockbar",
        ] {
            let advice = managed_elsewhere(Path::new(p)).unwrap_or_default();
            assert!(advice.contains("--cask"), "{p}: {advice}");
            assert!(advice.contains("Bin"), "{p}: {advice}");
        }
        // A Homebrew formula install still gets the formula command.
        let advice = managed_elsewhere(Path::new(
            "/opt/homebrew/Cellar/flockbar/0.1.0/bin/flockbar",
        ))
        .unwrap();
        assert!(advice.contains("brew uninstall flockbar"), "{advice}");
    }
}
