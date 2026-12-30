//! Bringing a session's window to the front ("jump to it").
//!
//! How exact this can be depends on the app:
//!   * iTerm and Terminal: the exact tab, found by its terminal (tty).
//!   * Ghostty: the exact tab when its title matches the session's name
//!     (Claude Code sets the title to the session name), otherwise just
//!     Ghostty itself. Ghostty's scripting can't report a tab's tty yet.
//!   * tmux: the right pane is selected first, then its terminal app is
//!     brought forward.
//!   * Any other Mac app (VS Code, Cursor, the Claude desktop app...): the
//!     app is brought forward.
//!   * Windows: the hosting app's window is brought forward.
//!   * Linux: not supported yet.
//!   * Sessions inside a Docker container: never. They have no window on
//!     this computer; we say how to open one instead.
//!
//! The first time it controls iTerm, Terminal or Ghostty, macOS asks
//! whether to allow it ("... wants to control ..."). That's expected.

#[cfg(target_os = "macos")]
use crate::host;
use crate::procs::run;
use crate::Session;

/// What happened, for a message to the user.
#[derive(Debug, PartialEq, Eq)]
pub enum Focused {
    /// The exact tab or pane is now in front.
    Tab,
    /// The app is in front, but we couldn't pick the tab.
    App(String),
}

/// Bring session `s` to the front. Returns whether we reached the exact
/// tab, or only the app, or an error message to show the person.
pub fn focus(s: &Session) -> Result<Focused, String> {
    // A session inside a container runs in Docker's own virtual machine,
    // not in any app here, so there's nothing to bring forward.
    if let Some(name) = &s.host.container {
        return Err(format!(
            "This session is inside the Docker container \"{name}\"; \
             open it with: docker exec -it {name} sh"
        ));
    }
    // tmux first: choose the pane, so whichever terminal shows that tmux
    // session is already on the right one when it comes forward.
    if let Some(target) = &s.host.tmux_target {
        run("tmux", &["select-window", "-t", target]);
        run("tmux", &["select-pane", "-t", target]);
    }
    platform_focus(s)
}

/// How well jumping to a session is likely to work, without trying it.
/// Used by `flockbar doctor`.
#[derive(Debug, PartialEq, Eq)]
pub enum Likely {
    /// The exact tab or pane should come to the front.
    ExactTab,
    /// The app should come to the front, but not a particular tab.
    AppOnly,
    /// Jumping won't work for this session.
    NotSupported,
}

/// Predict what `focus` would manage for session `s` on system `os`
/// (`std::env::consts::OS`: "macos", "windows", "linux", ...), with a short
/// reason. It follows the same choices as `focus` and `platform_focus`
/// below, so keep the two in step. The system is a parameter so the tests
/// can check every system's answer on any computer.
pub fn likely(s: &Session, os: &str) -> (Likely, &'static str) {
    use Likely::*;
    if s.host.container.is_some() {
        return (NotSupported, "it runs inside a Docker container");
    }
    match os {
        "macos" => {
            let app = s.host.label.split(" / ").next().unwrap_or("");
            match app {
                "iTerm" | "Terminal" if s.tty.is_some() => {
                    (ExactTab, "found by its terminal (tty)")
                }
                "Ghostty" if !s.name.is_empty() => (
                    ExactTab,
                    "found by its tab title, if exactly one tab matches the name",
                ),
                _ if s
                    .host
                    .app_exe
                    .as_deref()
                    .and_then(crate::host::app_bundle_path)
                    .is_some() =>
                {
                    if s.host.tmux_target.is_some() {
                        (
                            AppOnly,
                            "selects the tmux pane, then brings the app forward",
                        )
                    } else {
                        (AppOnly, "this app can't be asked for a particular tab")
                    }
                }
                _ => (NotSupported, "couldn't find which app it's in"),
            }
        }
        "windows" if s.host.app_pid.is_some() => (AppOnly, "brings the app's window forward"),
        "windows" => (NotSupported, "couldn't find which app it's in"),
        _ => (NotSupported, "jumping isn't supported on this system yet"),
    }
}

#[cfg(target_os = "macos")]
fn platform_focus(s: &Session) -> Result<Focused, String> {
    let app = s.host.label.split(" / ").next().unwrap_or("");
    let tty = s.tty.as_deref().map(|t| format!("/dev/{t}"));

    // Each script receives the tty or name as an argument (argv), never
    // pasted into the script text, so odd names can't break it.
    let exact_tab = match (app, &tty) {
        ("iTerm", Some(tty)) => osascript(ITERM, &[tty])? == "tab",
        ("Terminal", Some(tty)) => osascript(TERMINAL, &[tty])? == "tab",
        ("Ghostty", _) if !s.name.is_empty() => osascript(GHOSTTY, &[&s.name])? == "tab",
        _ => false,
    };
    if exact_tab {
        return Ok(Focused::Tab);
    }

    // Fallback: bring the whole app forward. `open -a` needs no special
    // permission.
    let bundle = s
        .host
        .app_exe
        .as_deref()
        .and_then(host::app_bundle_path)
        .ok_or_else(|| format!("Couldn't find the app for this session ({}).", s.host.label))?;
    let ok = std::process::Command::new(crate::procs::system_tool("open"))
        .args(["-a", &bundle])
        .status()
        .map(|st| st.success())
        .unwrap_or(false);
    if ok {
        Ok(Focused::App(app.to_string()))
    } else {
        Err(format!("Couldn't bring {app} to the front."))
    }
}

#[cfg(target_os = "macos")]
fn osascript(script: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(crate::procs::system_tool("osascript"))
        .arg("-e")
        .arg(script)
        .args(args)
        .output()
        .map_err(|e| format!("Couldn't run osascript: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        // Most often: permission to control the app was declined. Fall
        // back to bringing the app forward rather than failing outright.
        Ok(String::new())
    }
}

#[cfg(target_os = "macos")]
const ITERM: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "iTerm"
        repeat with w in windows
            repeat with t in tabs of w
                repeat with s in sessions of t
                    if tty of s is want then
                        select w
                        select t
                        select s
                        activate
                        return "tab"
                    end if
                end repeat
            end repeat
        end repeat
    end tell
    return "none"
end run
"#;

#[cfg(target_os = "macos")]
const TERMINAL: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "Terminal"
        repeat with w in windows
            repeat with t in tabs of w
                if tty of t is want then
                    set selected of t to true
                    set index of w to 1
                    activate
                    return "tab"
                end if
            end repeat
        end repeat
    end tell
    return "none"
end run
"#;

/// Ghostty titles look like "✳ Session name": a status symbol, a space,
/// then the name. Only jump when exactly one tab matches, so two sessions
/// with similar names never send you to the wrong one.
#[cfg(target_os = "macos")]
const GHOSTTY: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "Ghostty"
        set found to {}
        repeat with t in terminals
            set n to name of t
            if n is want or n ends with (" " & want) then set end of found to t
        end repeat
        if (count of found) is 1 then
            focus (item 1 of found)
            activate
            return "tab"
        end if
    end tell
    return "none"
end run
"#;

#[cfg(windows)]
fn platform_focus(s: &Session) -> Result<Focused, String> {
    let pid = s
        .host
        .app_pid
        .ok_or_else(|| format!("Couldn't find the app for this session ({}).", s.host.label))?;
    // WScript.Shell's AppActivate brings a process's main window forward.
    // The pid goes in through an environment variable, not the script text.
    use std::os::windows::process::CommandExt;
    // No console window flashing up when this runs from the tray app.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(crate::procs::system_tool("powershell.exe"))
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "if ((New-Object -ComObject WScript.Shell).AppActivate([int]$env:CS_PID)) { 'ok' }",
        ])
        .env("CS_PID", pid.to_string())
        .output()
        .map_err(|e| format!("Couldn't run PowerShell: {e}"))?;
    if String::from_utf8_lossy(&out.stdout).trim() == "ok" {
        Ok(Focused::App(s.host.label.clone()))
    } else {
        Err(format!(
            "Windows didn't let {} come to the front.",
            s.host.label
        ))
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn platform_focus(_s: &Session) -> Result<Focused, String> {
    Err("Jumping to a session's window isn't supported on Linux yet.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Host;

    /// A session in `label`, with an app path when `exe` is given.
    fn session(label: &str, exe: Option<&str>, tty: Option<&str>, name: &str) -> Session {
        Session {
            pid: 1,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: label.into(),
            tty: tty.map(str::to_string),
            status: "?".into(),
            name: name.into(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Host {
                label: label.into(),
                app_pid: exe.map(|_| 10),
                app_exe: exe.map(str::to_string),
                ..Default::default()
            },
        }
    }

    #[test]
    fn predicts_jumping_on_macos() {
        let iterm = session(
            "iTerm",
            Some("/Applications/iTerm.app/Contents/MacOS/iTerm2"),
            Some("ttys004"),
            "",
        );
        assert_eq!(likely(&iterm, "macos").0, Likely::ExactTab);

        let ghostty = "/Applications/Ghostty.app/Contents/MacOS/ghostty";
        let named = session("Ghostty", Some(ghostty), Some("ttys001"), "Fix tests");
        assert_eq!(likely(&named, "macos").0, Likely::ExactTab);
        let unnamed = session("Ghostty", Some(ghostty), Some("ttys001"), "");
        assert_eq!(likely(&unnamed, "macos").0, Likely::AppOnly);

        let code = session(
            "Visual Studio Code",
            Some("/Applications/Visual Studio Code.app/Contents/MacOS/Electron"),
            Some("ttys002"),
            "",
        );
        assert_eq!(likely(&code, "macos").0, Likely::AppOnly);

        let unknown = session("unknown", None, None, "");
        assert_eq!(likely(&unknown, "macos").0, Likely::NotSupported);
    }

    #[test]
    fn predicts_jumping_elsewhere() {
        let wt = session(
            "Windows Terminal",
            Some(r"C:\x\WindowsTerminal.exe"),
            None,
            "",
        );
        assert_eq!(likely(&wt, "windows").0, Likely::AppOnly);
        assert_eq!(
            likely(&session("unknown", None, None, ""), "windows").0,
            Likely::NotSupported
        );
        assert_eq!(likely(&wt, "linux").0, Likely::NotSupported);

        let mut boxed = session("Docker: agent-box", None, None, "");
        boxed.host.container = Some("agent-box".into());
        assert_eq!(likely(&boxed, "macos").0, Likely::NotSupported);
    }
}
