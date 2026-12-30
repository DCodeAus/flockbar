//! "Open at login". macOS: its own login items (System Settings › General ›
//! Login Items), the method Apple recommends from macOS 13; no helper
//! files are installed. Windows: the per-user startup list in the registry.
//! Linux: an autostart file, ~/.config/autostart/flockbar.desktop (or under
//! $XDG_CONFIG_HOME), the standard way to start an app at login on every
//! major Linux desktop. Unticking deletes the file.

#[cfg(target_os = "macos")]
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// What macOS says about this app's login item.
#[cfg(target_os = "macos")]
fn status() -> SMAppServiceStatus {
    // SAFETY: a plain call into Apple's ServiceManagement framework,
    // asking about this app's own login item.
    unsafe { SMAppService::mainAppService().status() }
}

/// Windows: the per-user "Run" list in the registry, the standard
/// place for apps that start when you sign in (no admin rights needed;
/// it also appears under Settings › Apps › Startup).
#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_NAME: &str = "Flockbar";

/// Run Windows' own `reg.exe` (by full path, without a console window).
/// Found the same way as every other system tool (procs::find_tool, in
/// the Windows folder), never by bare name: that would search the current
/// folder and PATH, where a planted `reg.exe` could run instead. If it
/// can't be found, this fails and "Open at login" shows as unavailable.
/// Also used by notify.rs. True if it succeeded.
#[cfg(windows)]
pub fn reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(exe) = flockbar::procs::find_tool("reg.exe") else {
        return false;
    };
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Can "Open at login" be changed here? Only Windows can be missing what
/// it needs (`reg.exe`, if the SystemRoot variable isn't set).
pub fn available() -> bool {
    #[cfg(windows)]
    {
        flockbar::procs::find_tool("reg.exe").is_some()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Like `reg`, but returns what it printed (None if it failed). Used by
/// notify.rs to read the registered `flockbar:` link command.
#[cfg(windows)]
pub fn reg_output(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Found by full path, like `reg` above.
    let exe = flockbar::procs::find_tool("reg.exe")?;
    let out = std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Will the app start at login?
pub fn is_on() -> bool {
    #[cfg(target_os = "macos")]
    {
        status() == SMAppServiceStatus::Enabled
    }
    #[cfg(windows)]
    {
        reg(&["query", RUN_KEY, "/v", RUN_NAME])
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        autostart_is_on()
    }
}

/// Turn starting at login on or off.
pub fn set(on: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: registering or unregistering this app's own login item.
        let service = unsafe { SMAppService::mainAppService() };
        // SAFETY: plain calls on that service object, which report any
        // failure as an NSError rather than through undefined behaviour.
        let result = unsafe {
            if on {
                service.registerAndReturnError()
            } else {
                service.unregisterAndReturnError()
            }
        };
        result.map_err(|e| e.localizedDescription().to_string())
    }
    #[cfg(windows)]
    {
        let ok = if on {
            // Start this same program, quoted in case the path has spaces.
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\"", exe.display());
            reg(&[
                "add", RUN_KEY, "/v", RUN_NAME, "/t", "REG_SZ", "/d", &value, "/f",
            ])
        } else {
            reg(&["delete", RUN_KEY, "/v", RUN_NAME, "/f"])
        };
        if ok {
            Ok(())
        } else {
            Err("couldn't change the startup setting".into())
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        autostart_set(on)
    }
}

// The Linux versions are ordinary functions, built on every system (but
// only used on Linux), so the code is at least checked by the compiler on
// a Mac or Windows build too.

/// Linux: is there an autostart file, not switched off inside? (Some
/// desktops' startup settings switch it off instead of deleting it.)
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn autostart_is_on() -> bool {
    flockbar::desktop_entry::autostart_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_some_and(|text| flockbar::desktop_entry::autostart_enabled(&text))
}

/// Linux: write or delete the autostart file.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn autostart_set(on: bool) -> Result<(), String> {
    use flockbar::desktop_entry;
    let file = desktop_entry::autostart_file().ok_or("no home folder")?;
    if on {
        // Start this same program, wherever it was installed.
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = desktop_entry::without_deleted_suffix(&exe);
        let text = desktop_entry::autostart_entry(&exe)
            .ok_or("the program's folder name can't go in an autostart file")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        // Written to a temporary file and then renamed, so a crash
        // mid-write never leaves a half-written file behind.
        let tmp = file.with_extension("desktop.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
    } else {
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// The menu item's text, mentioning when macOS wants you to approve it,
/// or when it can't be changed at all (see `available`).
pub fn menu_text() -> &'static str {
    if !available() {
        return "Open at login (unavailable)";
    }
    #[cfg(target_os = "macos")]
    if status() == SMAppServiceStatus::RequiresApproval {
        return "Open at login (approve in System Settings › Login Items)";
    }
    "Open at login"
}
