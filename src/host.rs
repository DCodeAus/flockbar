//! Working out which app a session lives in.
//!
//! We follow the chain of parent processes upwards, for example
//! `claude -> zsh -> login -> Ghostty`, until we reach something we can name:
//! a macOS app bundle (anything inside `Something.app/`) or a known terminal
//! program on Linux or Windows.

use crate::procs::{run, Proc};
use std::collections::HashMap;

/// Known terminal and editor programs that are not macOS app bundles
/// (Linux and Windows), mapped to a friendly name. Names are matched
/// exactly, so "Claude" (the Windows desktop app) never matches "claude"
/// (Claude Code itself).
const KNOWN: &[(&str, &str)] = &[
    // Windows (".exe" already removed)
    ("WindowsTerminal", "Windows Terminal"),
    ("Code", "VS Code"),
    ("Cursor", "Cursor"),
    ("Claude", "Claude"),
    ("Hyper", "Hyper"),
    ("Tabby", "Tabby"),
    ("mintty", "mintty"),
    // A shell started straight from the Start menu or a shortcut has
    // Explorer as its parent: that's the classic console window.
    ("explorer", "Windows console"),
    // Linux
    ("gnome-terminal-server", "GNOME Terminal"),
    ("gnome-terminal-", "GNOME Terminal"), // name cut to 15 characters
    ("ptyxis-agent", "Ptyxis"),
    ("ptyxis", "Ptyxis"),
    ("konsole", "Konsole"),
    ("kitty", "kitty"),
    ("alacritty", "Alacritty"),
    ("wezterm-gui", "WezTerm"),
    ("wezterm", "WezTerm"),
    ("foot", "foot"),
    ("tilix", "Tilix"),
    ("terminator", "Terminator"),
    ("xfce4-terminal", "Xfce Terminal"),
    ("xterm", "xterm"),
    ("urxvt", "urxvt"),
    ("ghostty", "Ghostty"),
    ("warp", "Warp"),
    ("code", "VS Code"),
    ("cursor", "Cursor"),
    ("zed", "Zed"),
];

/// Map tmux pane shell pids to "session:window.pane", so sessions inside
/// tmux show which pane they are in. Empty if tmux isn't running.
pub fn tmux_panes() -> HashMap<u32, String> {
    run(
        "tmux",
        &[
            "list-panes",
            "-a",
            "-F",
            "#{pane_pid} #{session_name}:#{window_index}.#{pane_index}",
        ],
    )
    .lines()
    .filter_map(|l| {
        let (pid, target) = l.split_once(' ')?;
        Some((pid.parse().ok()?, target.to_string()))
    })
    .collect()
}

/// The app a session lives in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Host {
    /// What we show, e.g. "Ghostty", "Visual Studio Code", "tmux main:1.0",
    /// "ssh" or "unknown".
    pub label: String,
    /// Process id of the app itself (e.g. Ghostty's), used to bring it to
    /// the front.
    pub app_pid: Option<u32>,
    /// The app's program path, e.g. "/Applications/Ghostty.app/...".
    pub app_exe: Option<String>,
    /// The tmux pane, e.g. "main:1.0", if the session is inside tmux.
    pub tmux_target: Option<String>,
    /// The Docker container's name, if the session runs inside one
    /// (see containers.rs). Such sessions can't be brought to the front.
    pub container: Option<String>,
    /// The container's full id, used to look up its folder.
    pub container_id: Option<String>,
}

/// Just the label, e.g. "Ghostty".
#[cfg(test)]
pub fn host_app(p: &Proc, by_pid: &HashMap<u32, &Proc>, tmux: &HashMap<u32, String>) -> String {
    find_host(p, by_pid, tmux).label
}

/// Work out which app is hosting process `p`.
pub fn find_host(p: &Proc, by_pid: &HashMap<u32, &Proc>, tmux: &HashMap<u32, String>) -> Host {
    // tmux, screen and ssh are worth mentioning even though they are not the
    // app: tmux's server is detached from the terminal that started it, so
    // the chain stops there rather than reaching Ghostty or iTerm.
    let mut via: Vec<String> = Vec::new();
    let mut tmux_target = None;
    // A session started as the pane's own program (`tmux new -s work
    // claude`) has no shell in between: the session itself is the pane.
    if let Some(target) = tmux.get(&p.pid) {
        via.push(format!("tmux {target}"));
        tmux_target = Some(target.clone());
    }
    let mut cur = by_pid.get(&p.ppid).copied();
    // How long the process one step down the chain has been running.
    let mut below = p.elapsed;
    let mut hops = 0;

    while let Some(q) = cur {
        hops += 1;
        // pid 1 is the system's own starter (launchd / systemd): the top.
        if hops > 64 || q.pid <= 1 {
            break;
        }
        // A parent must have started before its child, at every step up
        // the chain (the same rule as helpers::find_parents). If it didn't,
        // the real parent has exited and its id was handed to an unrelated
        // program, so stop rather than name the wrong app.
        if !crate::procs::could_be_parent(q, below) {
            break;
        }
        below = q.elapsed;
        if let Some(target) = tmux.get(&q.pid) {
            via.push(format!("tmux {target}"));
            tmux_target = Some(target.clone());
        } else if q.name.starts_with("tmux") {
            if !via.iter().any(|v| v.starts_with("tmux")) {
                via.push("tmux".into());
            }
        } else if q.name.eq_ignore_ascii_case("screen") {
            via.push("screen".into());
        } else if q.name.starts_with("sshd") {
            via.push("ssh".into());
        }

        if let Some(app) = app_bundle_name(&q.exe).or_else(|| known_name(&q.name)) {
            return Host {
                label: describe(Some(app), via),
                app_pid: Some(q.pid),
                app_exe: Some(q.exe.clone()),
                tmux_target,
                ..Default::default()
            };
        }
        cur = by_pid.get(&q.ppid).copied();
    }
    Host {
        label: describe(None, via),
        tmux_target,
        ..Default::default()
    }
}

/// Join the app name and anything noticed on the way, e.g.
/// "Ghostty / tmux main:1.0". With nothing at all, "unknown".
fn describe(app: Option<String>, via: Vec<String>) -> String {
    let mut parts: Vec<String> = app.into_iter().collect();
    // An ssh login passes through two sshd processes; say "ssh" once.
    for v in via {
        if !parts.contains(&v) {
            parts.push(v);
        }
    }
    if parts.is_empty() {
        "unknown".into()
    } else {
        parts.join(" / ")
    }
}

/// "/Applications/iTerm.app/Contents/MacOS/iTerm2" -> "/Applications/iTerm.app".
///
/// We take the first ".app" folder so helper programs nested inside an app
/// ("Code Helper.app" inside "Visual Studio Code.app") count as the outer
/// app.
pub fn app_bundle_path(exe: &str) -> Option<String> {
    let idx = exe.find(".app/")?;
    Some(exe[..idx + 4].to_string())
}

/// "/Applications/iTerm.app/Contents/MacOS/iTerm2" -> "iTerm": the app's
/// name as Finder shows it. Like `app_bundle_path`, it uses the first
/// ".app" folder, so a helper program nested inside an app is named after
/// the outer app.
pub fn app_bundle_name(exe: &str) -> Option<String> {
    let idx = exe.find(".app/")?;
    let name = exe[..idx].rsplit('/').next()?;
    (!name.is_empty()).then(|| name.to_string())
}

/// Is this process a terminal or editor app (a macOS app bundle or a known
/// terminal program)? Used by helpers.rs: an agent started inside a new
/// window is its own session, not a helper of whoever opened the window.
pub fn is_app(p: &Proc) -> bool {
    app_bundle_name(&p.exe).is_some() || known_name(&p.name).is_some()
}

/// Friendly name for a known non-Mac terminal, e.g. "konsole" -> "Konsole".
fn known_name(name: &str) -> Option<String> {
    KNOWN
        .iter()
        .find(|(prog, _)| *prog == name)
        .map(|(_, nice)| nice.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::fake;

    /// Build a process table from (pid, ppid, exe) and name the host of the
    /// last one.
    fn host_of(chain: &[(u32, u32, &str)], tmux: &[(u32, &str)]) -> String {
        let procs: Vec<Proc> = chain
            .iter()
            .map(|(p, pp, e)| fake(*p, *pp, e, ""))
            .collect();
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        let tmux: HashMap<u32, String> = tmux.iter().map(|(p, t)| (*p, t.to_string())).collect();
        host_app(procs.last().unwrap(), &by_pid, &tmux)
    }

    #[test]
    fn ghostty() {
        let h = host_of(
            &[
                (10, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
                (11, 10, "/usr/bin/login"),
                (12, 11, "-/bin/zsh"),
                (13, 12, "claude"),
            ],
            &[],
        );
        assert_eq!(h, "Ghostty");
    }

    #[test]
    fn vscode_helper_counts_as_vscode() {
        let h = host_of(
            &[
                (10, 1, "/Applications/Visual Studio Code.app/Contents/MacOS/Electron"),
                (
                    11,
                    10,
                    "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin)",
                ),
                (12, 11, "/bin/zsh"),
                (13, 12, "claude"),
            ],
            &[],
        );
        assert_eq!(h, "Visual Studio Code");
    }

    #[test]
    fn tmux_with_pane() {
        let h = host_of(
            &[(10, 1, "tmux"), (11, 10, "-zsh"), (12, 11, "claude")],
            &[(11, "work:2.0")],
        );
        assert_eq!(h, "tmux work:2.0");
    }

    #[test]
    fn tmux_pane_running_the_session_itself() {
        // `tmux new-window claude`: no shell, the session is the pane.
        let h = host_of(&[(10, 1, "tmux"), (12, 10, "claude")], &[(12, "work:1.0")]);
        assert_eq!(h, "tmux work:1.0");
    }

    #[test]
    fn ssh_on_linux_terminal() {
        let h = host_of(
            &[
                (10, 1, "/usr/sbin/sshd"),
                (11, 10, "sshd-session"),
                (12, 11, "bash"),
                (13, 12, "claude"),
            ],
            &[],
        );
        assert_eq!(h, "ssh");

        let h = host_of(
            &[
                (10, 1, "/usr/libexec/gnome-terminal-server"),
                (11, 10, "bash"),
                (12, 11, "claude"),
            ],
            &[],
        );
        assert_eq!(h, "GNOME Terminal");
    }

    #[test]
    fn windows_terminal() {
        let h = host_of(
            &[
                (
                    10,
                    1,
                    r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal",
                ),
                (11, 10, "pwsh"),
                (12, 11, "claude"),
            ],
            &[],
        );
        assert_eq!(h, "Windows Terminal");
    }

    #[test]
    fn reused_parent_id_is_not_trusted() {
        let procs = [
            Proc {
                elapsed: 5,
                ..fake(
                    10,
                    1,
                    "/Applications/Ghostty.app/Contents/MacOS/ghostty",
                    "",
                )
            },
            Proc {
                elapsed: 500,
                ..fake(12, 10, "claude", "")
            },
        ];
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        assert_eq!(host_app(&procs[1], &by_pid, &HashMap::new()), "unknown");

        // Further up the chain too: the shell is genuine, but the "app"
        // above it started after the shell (yet before claude), so its id
        // was reused and it isn't named.
        let procs: Vec<Proc> = [
            (
                10,
                1,
                "/Applications/Ghostty.app/Contents/MacOS/ghostty",
                300,
            ),
            (11, 10, "-zsh", 900),
            (12, 11, "claude", 200),
        ]
        .iter()
        .map(|(p, pp, e, el)| Proc {
            elapsed: *el,
            ..fake(*p, *pp, e, "")
        })
        .collect();
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        assert_eq!(host_app(&procs[2], &by_pid, &HashMap::new()), "unknown");
    }

    #[test]
    fn host_details_for_focusing() {
        let procs: Vec<Proc> = [
            (10, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
            (11, 10, "-zsh"),
            (12, 11, "claude"),
        ]
        .iter()
        .map(|(p, pp, e)| fake(*p, *pp, e, ""))
        .collect();
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        let h = find_host(&procs[2], &by_pid, &HashMap::new());
        assert_eq!(h.app_pid, Some(10));
        assert_eq!(
            app_bundle_path(h.app_exe.as_deref().unwrap()).as_deref(),
            Some("/Applications/Ghostty.app")
        );
    }

    #[test]
    fn nothing_found() {
        assert_eq!(host_of(&[(12, 1, "claude")], &[]), "unknown");
    }

    #[test]
    fn bundle_names() {
        assert_eq!(
            app_bundle_name("/Applications/iTerm.app/Contents/MacOS/iTerm2").as_deref(),
            Some("iTerm")
        );
        assert_eq!(app_bundle_name("/bin/zsh"), None);
    }
}

/// Property tests: proptest makes up hundreds of random process tables
/// (including impossible ones, with loops and reused ids) and checks that
/// working out the app never panics or gets stuck, and that app bundle
/// paths are read correctly.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    /// A program path: sometimes inside an app bundle, sometimes a known
    /// terminal, sometimes anything at all.
    fn exe() -> impl Strategy<Value = String> {
        prop_oneof![
            "/Applications/[A-Za-z ]{1,10}\\.app/Contents/MacOS/[a-z]{1,6}",
            Just("tmux".to_string()),
            Just("sshd".to_string()),
            Just("screen".to_string()),
            Just("konsole".to_string()),
            Just("zsh".to_string()),
            any::<String>(),
        ]
    }

    proptest! {
        #[test]
        fn find_host_never_panics_or_hangs(
            table in prop::collection::vec((0u32..20, 0u32..20, exe(), any::<u64>()), 1..20),
            tmux in prop::collection::hash_map(0u32..20, "[a-z]{1,4}:[0-9]\\.[0-9]", 0..3),
        ) {
            let procs: Vec<Proc> = table
                .iter()
                .map(|(pid, ppid, exe, elapsed)| Proc {
                    pid: *pid,
                    ppid: *ppid,
                    tty: None,
                    elapsed: *elapsed,
                    name: exe.rsplit('/').next().unwrap_or("").to_string(),
                    exe: exe.clone(),
                    args: String::new(),
                })
                .collect();
            let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
            for p in &procs {
                let h = find_host(p, &by_pid, &tmux);
                prop_assert!(!h.label.is_empty());
            }
        }

        #[test]
        fn bundle_helpers_never_panic(exe in any::<String>()) {
            let _ = app_bundle_name(&exe);
            if let Some(path) = app_bundle_path(&exe) {
                prop_assert!(path.ends_with(".app"));
                prop_assert!(exe.starts_with(&path));
            }
        }

        /// The first ".app" in the path names the app, so helpers nested
        /// inside count as the outer app.
        #[test]
        fn bundle_name_is_the_outer_app(
            folder in "(/[A-Za-z0-9 ]{1,8}){0,2}",
            app in "[A-Za-z0-9 ]{1,12}",
            helper in "[A-Za-z0-9 ]{0,12}",
        ) {
            let exe = format!("{folder}/{app}.app/Contents/Frameworks/{helper}.app/Contents/MacOS/x");
            prop_assert_eq!(app_bundle_name(&exe), Some(app.clone()));
            prop_assert_eq!(app_bundle_path(&exe), Some(format!("{folder}/{app}.app")));
        }
    }
}
