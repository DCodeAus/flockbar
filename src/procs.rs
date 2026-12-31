//! Reading the process list: which programs are running, who started them,
//! and which of them are Claude Code.
//!
//! macOS: we ask the system directly (procs/macos.rs), the same way `ps`
//! does, without starting `ps`.
//! Linux: we read /proc directly (procs/linux.rs).
//! On either, if that fails we fall back to running the built-in `ps`.
//! Windows: there is no `ps`, so we ask Windows directly through the
//! `sysinfo` library.

use std::collections::HashMap;
use std::process::Command;

/// One running process, as the operating system reports it.
#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    /// The process that started this one (its "parent").
    pub ppid: u32,
    /// Terminal the process is attached to, e.g. "ttys004" or "pts/2".
    /// None when it has no terminal (the desktop app, background jobs, and
    /// always on Windows, which has no equivalent).
    pub tty: Option<String>,
    /// Seconds the process has been running.
    pub elapsed: u64,
    /// Short program name, e.g. "claude", "zsh", "ghostty". On Windows the
    /// ".exe" is dropped, so claude.exe is "claude" here too.
    pub name: String,
    /// Full program path where known, e.g.
    /// "/Applications/Ghostty.app/Contents/MacOS/ghostty". Used to name the
    /// app a session lives in.
    pub exe: String,
    /// The whole command line, used to spot Claude started through `node`.
    pub args: String,
}

// Its parsing is plain text handling, so it's also built for tests on
// every system.
#[cfg(any(target_os = "linux", test, feature = "fuzzing"))]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
pub(crate) mod macos;

/// Every process on the machine.
///
/// On macOS and Linux this asks the system directly: starting `ps` twice
/// every refresh used more CPU than everything else Flockbar does (see
/// docs/PERFORMANCE.md). If that comes back empty (it shouldn't), `ps` is
/// run instead, so the list is never lost.
#[cfg(unix)]
pub fn read_process_table() -> Vec<Proc> {
    #[cfg(target_os = "macos")]
    let direct = macos::read();
    #[cfg(target_os = "linux")]
    let direct = linux::read();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let direct = Vec::new();
    if !direct.is_empty() {
        crate::debug::log!("process table: {} processes, read directly", direct.len());
        return direct;
    }
    crate::debug::log!("process table: couldn't read it directly, falling back to ps");
    read_with_ps()
}

/// How long each `ps` call in the fallback may take. Listing every
/// process normally takes a few hundredths of a second.
#[cfg(unix)]
const PS_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Run `ps` and return every process on the machine. The fallback when the
/// system can't be asked directly. We use `ps` (on every Mac and Linux box)
/// because it sees every app's processes and also gives us the terminal
/// (tty).
#[cfg(unix)]
pub(crate) fn read_with_ps() -> Vec<Proc> {
    // First call: the short columns, with the program last because its path
    // can contain spaces ("Visual Studio Code.app"). `-A` = all processes,
    // `-ww` = don't cut long lines short.
    // Each call gets `PS_LIMIT`, so a stuck `ps` costs one refresh at
    // most a few seconds instead of hanging it.
    let ps = |cols: &str| run_for("ps", &["-A", "-ww", "-o", cols], PS_LIMIT).unwrap_or_default();
    let main = ps("pid=,ppid=,tty=,etime=,comm=");
    // Second call: full command lines, to recognise npm installs of Claude
    // that run as `node .../@anthropic-ai/claude-code/cli.js`.
    let args = parse_ps_args(&ps("pid=,args="));

    main.lines()
        .filter_map(|line| parse_ps_line(line, &args))
        .map(|mut p| {
            // The parsed line only has what `ps` printed; on Linux that's
            // a short name, so look up the full path now.
            p.exe = full_exe(p.pid, &p.exe);
            p
        })
        .collect()
}

/// Read `ps -o pid=,args=` output ("<pid> <whole command line>" per line)
/// into a lookup from process id to command line.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_ps_args(full: &str) -> HashMap<u32, String> {
    full.lines()
        .filter_map(|l| {
            let (pid, rest) = l.trim_start().split_once(char::is_whitespace)?;
            Some((pid.parse().ok()?, rest.trim().to_string()))
        })
        .collect()
}

/// Return every process on a Windows machine.
#[cfg(windows)]
pub fn read_process_table() -> Vec<Proc> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

    // Ask for each process's program path and command line. (Not its
    // folder: reading that for every process is slow, so cwd_of asks for it
    // only for the Claude sessions.)
    // Since sysinfo 0.40, setting up can fail; with nothing to read, list
    // no processes rather than crash.
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    sys.processes()
        .values()
        .map(|p| {
            let exe = p
                .exe()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default();
            Proc {
                pid: p.pid().as_u32(),
                ppid: p.parent().map(|pp| pp.as_u32()).unwrap_or(0),
                tty: None,
                elapsed: p.run_time(),
                name: strip_exe(&p.name().to_string_lossy()),
                exe,
                args: join_args(p.cmd().iter().map(|a| a.to_string_lossy())),
            }
        })
        .collect()
}

/// Join a process's arguments into one command line, the way Windows
/// itself writes them, so agents.rs can split it back into the same
/// arguments (`agents::words`): `C:\Program Files\nodejs\node.exe`
/// stays one word. Windows only hands us the arguments as a list, so this
/// is where the line is made.
///
/// An argument that is empty or has a space or a `"` in it goes in double
/// quotes. Inside, a `"` is written `\"`, and backslashes just before a
/// `"` (or before the closing quote) are doubled, so they aren't read as
/// escaping it. Other backslashes, as in paths, are left as they are.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn join_args<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> String {
    args.into_iter()
        .map(|a| quote_arg(a.as_ref()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// One argument, quoted if it needs to be (see `join_args`).
#[cfg_attr(not(windows), allow(dead_code))]
fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains(|c: char| c.is_whitespace() || c == '"') {
        return a.to_string();
    }
    let mut out = String::with_capacity(a.len() + 2);
    out.push('"');
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // Each backslash before it doubled, then one more to make
                // the quote an ordinary character.
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    // Backslashes before the closing quote are doubled too.
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// "claude.exe" -> "claude", "WindowsTerminal.exe" -> "WindowsTerminal".
#[cfg_attr(not(windows), allow(dead_code))]
pub fn strip_exe(name: &str) -> String {
    let n = name.len();
    if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".exe") {
        name[..n - 4].to_string()
    } else {
        name.to_string()
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_ps_line(line: &str, args: &HashMap<u32, String>) -> Option<Proc> {
    let mut it = line.split_whitespace();
    let pid: u32 = it.next()?.parse().ok()?;
    let ppid: u32 = it.next()?.parse().ok()?;
    let tty = match it.next()? {
        "??" | "?" | "-" => None,
        t => Some(t.to_string()),
    };
    let elapsed = parse_etime(it.next()?)?;
    let comm = it.collect::<Vec<_>>().join(" ");
    let args = args.get(&pid).cloned().unwrap_or_default();
    // Only the text: no looking the pid up on this computer, so the result
    // depends on the line alone (tests and fuzzing rely on that).
    // read_with_ps fills in the full program path afterwards.
    Some(proc_as_given(pid, ppid, tty, elapsed, &comm, args))
}

/// Build a Proc on macOS or Linux, the same way whether the details came
/// from `ps` or straight from the system. `comm` is the program as `ps -o
/// comm` shows it: on macOS the first word of its command line ("claude",
/// "-/bin/zsh", or a full path), on Linux a short name ("claude").
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn from_parts(
    pid: u32,
    ppid: u32,
    tty: Option<String>,
    elapsed: u64,
    comm: &str,
    args: String,
) -> Proc {
    let mut p = proc_as_given(pid, ppid, tty, elapsed, comm, args);
    p.exe = full_exe(pid, comm);
    p
}

/// A Proc from the details exactly as given, with `comm` as the program
/// path: nothing is looked up on the running system.
#[cfg_attr(windows, allow(dead_code))]
fn proc_as_given(
    pid: u32,
    ppid: u32,
    tty: Option<String>,
    elapsed: u64,
    comm: &str,
    args: String,
) -> Proc {
    Proc {
        pid,
        ppid,
        tty,
        elapsed,
        exe: comm.to_string(),
        name: comm.rsplit('/').next().unwrap_or(comm).to_string(),
        args,
    }
}

/// The program's full path. macOS `ps` already gives it; Linux `ps` only
/// gives a short name, so there we read the /proc/<pid>/exe link instead.
#[cfg_attr(windows, allow(dead_code))]
fn full_exe(_pid: u32, comm: &str) -> String {
    #[cfg(target_os = "linux")]
    if let Ok(p) = std::fs::read_link(format!("/proc/{_pid}/exe")) {
        return p.to_string_lossy().into_owned();
    }
    comm.to_string()
}

/// A process's current folder, used when Claude's own status file doesn't
/// say. Linux has it in /proc; on macOS we ask `lsof`; on Windows we ask
/// Windows for just this one process.
pub fn cwd_of(pid: u32) -> Option<String> {
    #[cfg(windows)]
    {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
        let pid = Pid::from_u32(pid);
        let mut sys = System::new().ok()?;
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_cwd(UpdateKind::Always),
        );
        sys.process(pid)
            .and_then(|p| p.cwd())
            .map(|c| c.to_string_lossy().into_owned())
            .filter(|c| !c.is_empty())
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd"))
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // `lsof -Fn` prints the folder on a line starting with "n".
        let out = run("lsof", &["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]);
        out.lines()
            .find_map(|l| l.strip_prefix('n').map(str::to_string))
    }
}

/// Turn ps's elapsed time ("[[dd-]hh:]mm:ss") into seconds.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest
        .split(':')
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match parts.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    // Checked arithmetic: absurdly big numbers give None instead of
    // overflowing (which would crash a debug build).
    days.checked_mul(86400)?
        .checked_add(h.checked_mul(3600)?)?
        .checked_add(m.checked_mul(60)?)?
        .checked_add(sec)
}

/// How many seconds a parent may seem to have started after its child and
/// still count as its parent. Run times are whole seconds, and on Windows
/// each process's run time is worked out separately, so a parent and child
/// started in the same instant can come out a second apart. A reused id
/// belongs to a program started long after the child, so this slack
/// doesn't let one through in practice.
const START_SLACK_SECS: u64 = 1;

/// Could `parent` really be the parent of a process that has been running
/// for `child_elapsed` seconds? A parent must have started no later than
/// its child. If it seems to have started after, the real parent has
/// exited and the system handed its process id to an unrelated program,
/// so callers stop following the chain rather than guess.
///
/// Used at every step up a chain of parents (host::find_host,
/// helpers::find_parents), so both apply the same rule.
pub fn could_be_parent(parent: &Proc, child_elapsed: u64) -> bool {
    parent.elapsed.saturating_add(START_SLACK_SECS) >= child_elapsed
}

/// The folders searched for system tools, in order: the system's own
/// folders first, then where Homebrew (Mac and Linux) and Snap put
/// programs. Apps opened from Finder get a minimal PATH without the
/// Homebrew folders, so they're listed here instead of read from PATH.
#[cfg(unix)]
const TOOL_DIRS: &[&str] = &[
    "/bin",
    "/usr/bin",
    "/usr/sbin",
    "/sbin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/home/linuxbrew/.linuxbrew/bin",
    "/snap/bin",
];

/// The full path of a system tool, e.g. "ps" -> Some("/bin/ps"), or None
/// if it isn't in any of the known folders.
///
/// Running tools by bare name would use the first match on PATH, so a
/// same-named program planted earlier on PATH could run instead (and feed
/// us false information). So PATH is never used: a tool that isn't in one
/// of the known folders (`TOOL_DIRS`; on Windows, the Windows folder) is
/// treated as not installed, and whatever needed it is simply skipped.
pub fn find_tool(name: &str) -> Option<String> {
    #[cfg(unix)]
    {
        find_in(TOOL_DIRS, name)
    }
    #[cfg(windows)]
    {
        // Windows' own tools: PowerShell (window focus, uninstall,
        // notifications) and the registry tool, used by `flockbar doctor`
        // to check the tray app's "start at sign-in" entry.
        let sub = if name.eq_ignore_ascii_case("powershell.exe") {
            "System32\\WindowsPowerShell\\v1.0\\powershell.exe"
        } else if name.eq_ignore_ascii_case("reg.exe") {
            "System32\\reg.exe"
        } else if name.eq_ignore_ascii_case("netstat.exe") {
            // Used to check which program is listening on a local model
            // server's port (models.rs).
            "System32\\netstat.exe"
        } else {
            return None;
        };
        let root = std::env::var_os("SystemRoot")?;
        Some(format!("{}\\{sub}", root.to_string_lossy()))
    }
}

/// The first `dir/name` that is a file, as a full path. A name with a
/// slash in it is refused, so it can't reach outside those folders.
#[cfg(unix)]
fn find_in(dirs: &[&str], name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|dir| format!("{dir}/{name}"))
        .find(|path| std::path::Path::new(path).is_file())
}

/// Like `find_tool`, for passing straight to `Command::new`: the full path,
/// or "" when the tool isn't installed. Starting "" always fails (it's
/// never looked up on PATH), so the caller sees an ordinary "couldn't run
/// it" error and carries on without that tool.
pub fn system_tool(name: &str) -> String {
    find_tool(name).unwrap_or_default()
}

/// How long `run` lets a tool take before giving up on it. The tools run
/// this way (ps, lsof, tmux, ioreg, pmset, sysctl, reg) answer in well
/// under a second; a stuck one (tmux waiting on a dead server, say) must
/// not freeze the refresh, so after this long we stop it and carry on as
/// if it printed nothing.
pub const RUN_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Run a system tool and return what it printed, or "" if it isn't
/// installed or takes longer than `RUN_LIMIT`. Arguments are passed
/// directly (no shell), so nothing in them can be interpreted as extra
/// commands.
pub fn run(cmd: &str, args: &[&str]) -> String {
    run_for(cmd, args, RUN_LIMIT).unwrap_or_default()
}

/// The least time we wait for the rest of a tool's output once it has
/// exited (otherwise we wait until its time limit runs out). Normally the
/// pipe closes the moment the tool ends and the output is there at once.
/// It only stays open if the tool left a program of its own running in
/// the background, holding the pipe; then we stop waiting instead of
/// waiting for that program to finish.
const DRAIN_LIMIT: std::time::Duration = std::time::Duration::from_millis(200);

/// Like `run`, but gives up after `limit`: the tool is stopped and None
/// is returned, so a stuck tool can't hold up the refresh. Also None if it
/// couldn't be started, or if it exited but something it started in the
/// background kept its output open. Its output is returned whatever its
/// exit code (lsof, for one, exits with 1 when it finds nothing).
/// (containers.rs has its own version for Docker, which shares one
/// deadline across several calls.)
pub fn run_for(cmd: &str, args: &[&str], limit: std::time::Duration) -> Option<String> {
    run_status_for(cmd, args, limit).map(|(_, out)| out)
}

/// Like `run_for`, but also says whether the tool succeeded (exit code
/// 0), for tools whose answer is in their exit code rather than their
/// output: `reg query` for a missing value, say, prints nothing and exits
/// with 1. None in the same cases as `run_for`.
pub fn run_status_for(
    cmd: &str,
    args: &[&str],
    limit: std::time::Duration,
) -> Option<(bool, String)> {
    let program = system_tool(cmd);
    if program.is_empty() {
        crate::debug::log!("didn't run {cmd}: it isn't installed");
        return None;
    }
    let mut command = Command::new(program);
    command.args(args);
    run_command_for(command, limit)
}

/// Like `run_status_for`, but takes a ready-made command (its program
/// already found by full path, through `system_tool`), for callers that
/// also set environment variables: the Windows notifications pass their
/// text to PowerShell that way, never in the script. Its input is
/// nothing, its errors are thrown away, and on Windows no console window
/// shows.
pub fn run_command_for(mut command: Command, limit: std::time::Duration) -> Option<(bool, String)> {
    use std::io::Read;
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // No console window flashing up when this runs from the tray app.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // For the debug log (see debug.rs): which tool and how many
    // arguments, never the arguments themselves.
    let started = std::time::Instant::now();
    let what = if crate::debug::enabled() {
        describe_command(&command)
    } else {
        String::new()
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            crate::debug::log!("ran {what}: couldn't start it ({e})");
            return None;
        }
    };
    // Read what it prints on a helper thread. A tool with a lot to say
    // would otherwise fill the pipe and stall, waiting for us to read,
    // while we wait for it to finish. The helper hands the output back
    // through a channel, so we can stop waiting for it (see DRAIN_LIMIT).
    let mut stdout = child.stdout.take()?;
    let (send, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = send.send(buf);
    });
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // Too slow (or we lost track of it): stop it. Its pipe then
            // usually closes and the helper thread finishes by itself; if
            // something it started still holds the pipe, the helper is
            // left to finish whenever that program does.
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                crate::debug::log!(
                    "ran {}: stopped after {} ms, too slow (limit {} ms)",
                    what,
                    started.elapsed().as_millis(),
                    limit.as_millis()
                );
                return None;
            }
        }
    };
    // It has exited. Its output is normally complete at once, but a
    // program it left running in the background could hold the pipe open
    // for ever, so wait only until the time limit (or at least
    // DRAIN_LIMIT, so a busy computer that is slow to run the helper
    // thread doesn't lose a tool's answer). If that happens the output may
    // be incomplete, so we give nothing rather than half an answer; the
    // helper thread is left behind and ends when the pipe finally closes.
    let wait = deadline
        .saturating_duration_since(std::time::Instant::now())
        .max(DRAIN_LIMIT);
    let Ok(out) = output.recv_timeout(wait) else {
        crate::debug::log!(
            "ran {}: exited ({status}) after {} ms, but something it left running kept \
             its output open, so its answer was dropped",
            what,
            started.elapsed().as_millis()
        );
        return None;
    };
    crate::debug::log!(
        "ran {}: {status} in {} ms, {} bytes of output",
        what,
        started.elapsed().as_millis(),
        out.len()
    );
    Some((status.success(), String::from_utf8_lossy(&out).into_owned()))
}

/// "ps (3 arguments)": a command for the debug log. Only the program's
/// file name and how many arguments it was given: arguments can hold
/// window titles or session names (AppleScript, tmux), so they're never
/// written down.
fn describe_command(command: &Command) -> String {
    let program = std::path::Path::new(command.get_program())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = command.get_args().len();
    format!("{program} ({n} argument{})", if n == 1 { "" } else { "s" })
}

/// PowerShell's -EncodedCommand format: the script as UTF-16 (little
/// endian), then Base64. Passing a script this way avoids Windows'
/// command-line quoting rules, which can mangle quotes inside it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn encode_powershell(script: &str) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = match chunk.len() {
            3 => (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[2] as u32,
            2 => (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8,
            _ => (chunk[0] as u32) << 16,
        };
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (i, s) in sextets.iter().enumerate() {
            if i <= chunk.len() {
                out.push(B64[*s as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
pub fn fake(pid: u32, ppid: u32, exe: &str, args: &str) -> Proc {
    Proc {
        pid,
        ppid,
        tty: None,
        elapsed: 0,
        name: exe.rsplit(['/', '\\']).next().unwrap().to_string(),
        exe: exe.into(),
        args: args.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_debug_log_names_the_tool_but_not_its_arguments() {
        let mut c = Command::new("/usr/bin/osascript");
        c.args(["-e", "tell window \"secret project\""]);
        assert_eq!(describe_command(&c), "osascript (2 arguments)");
        let mut c = Command::new("/bin/ps");
        c.arg("-A");
        assert_eq!(describe_command(&c), "ps (1 argument)");
    }

    #[test]
    fn etime_formats() {
        assert_eq!(parse_etime("01:07"), Some(67));
        assert_eq!(parse_etime("02:04:59"), Some(2 * 3600 + 4 * 60 + 59));
        assert_eq!(
            parse_etime("35-19:27:53"),
            Some(35 * 86400 + 19 * 3600 + 27 * 60 + 53)
        );
        assert_eq!(parse_etime("junk"), None);
        assert_eq!(parse_etime("1:2:3:4"), None);
        // Too big to be a real run time: None, not an overflow crash.
        assert_eq!(parse_etime("18446744073709551615-00:00:00"), None);
    }

    #[test]
    fn parents_start_no_later_than_their_children() {
        let parent = |elapsed| Proc {
            elapsed,
            ..fake(10, 1, "zsh", "")
        };
        // Started earlier, or in the same second: a parent.
        assert!(could_be_parent(&parent(500), 100));
        assert!(could_be_parent(&parent(100), 100));
        // A second "later" is only rounding, not a different program.
        assert!(could_be_parent(&parent(99), 100));
        // Clearly started after the child: a reused id.
        assert!(!could_be_parent(&parent(98), 100));
        assert!(!could_be_parent(&parent(5), 500));
        // No overflow at the extremes.
        assert!(could_be_parent(&parent(u64::MAX), u64::MAX));
    }

    #[test]
    #[cfg(unix)]
    fn system_tools_use_full_paths() {
        let ps = system_tool("ps");
        assert!(ps.starts_with('/') && ps.ends_with("/ps"), "got {ps}");
        // Not installed: no path at all, never the bare name (which would
        // be looked up on PATH).
        assert_eq!(find_tool("no-such-tool-here"), None);
        assert_eq!(system_tool("no-such-tool-here"), "");
        assert_eq!(run("no-such-tool-here", &[]), "");
    }

    #[test]
    #[cfg(unix)]
    fn tools_come_only_from_the_given_folders() {
        let root = std::env::temp_dir().join(format!("fb-tools-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("tool"), "").unwrap();
        std::fs::write(a.join("tool"), "").unwrap();
        let (a_s, b_s) = (a.to_string_lossy(), b.to_string_lossy());
        // The first folder that has it wins.
        assert_eq!(find_in(&[&a_s, &b_s], "tool"), Some(format!("{a_s}/tool")));
        std::fs::remove_file(a.join("tool")).unwrap();
        assert_eq!(find_in(&[&a_s, &b_s], "tool"), Some(format!("{b_s}/tool")));
        // Not there, a folder rather than a file, or a name that tries to
        // reach elsewhere: not found.
        assert_eq!(find_in(&[&a_s], "tool"), None);
        assert_eq!(find_in(&[&root.to_string_lossy()], "a"), None);
        assert_eq!(find_in(&[&a_s], "../b/tool"), None);
        assert_eq!(find_in(&[&a_s], ""), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn tools_with_a_time_limit() {
        use std::time::{Duration, Instant};
        let limit = Duration::from_secs(5);
        assert_eq!(run_for("echo", &["hi"], limit).as_deref(), Some("hi\n"));
        // A non-zero exit still gives the output (here, none).
        assert_eq!(run_for("false", &[], limit).as_deref(), Some(""));
        assert_eq!(run_for("no-such-tool-here", &[], limit), None);
        // run_status_for also says whether it succeeded.
        assert_eq!(
            run_status_for("echo", &["hi"], limit),
            Some((true, "hi\n".to_string()))
        );
        assert_eq!(
            run_status_for("false", &[], limit),
            Some((false, String::new()))
        );
        assert_eq!(run_status_for("no-such-tool-here", &[], limit), None);
        // A tool that takes too long is stopped and gives nothing.
        let started = Instant::now();
        assert_eq!(run_for("sleep", &["10"], Duration::from_millis(200)), None);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    #[cfg(unix)]
    fn tools_that_leave_a_background_program_holding_the_output() {
        use std::time::{Duration, Instant};
        // `sh` exits at once, but the `sleep` it started keeps the output
        // pipe open. We must not wait the 30 seconds for it, only until
        // the time limit.
        let started = Instant::now();
        let out = run_for("sh", &["-c", "sleep 30 & echo hi"], Duration::from_secs(1));
        assert_eq!(out, None);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        // The same when it's stopped for taking too long.
        let started = Instant::now();
        let out = run_for(
            "sh",
            &["-c", "sleep 10 & sleep 10"],
            Duration::from_millis(200),
        );
        assert_eq!(out, None);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        // `run` has a limit too, and gives "" for a tool it gave up on.
        let started = Instant::now();
        assert_eq!(run("sh", &["-c", "sleep 30 & echo hi"]), "");
        assert!(
            started.elapsed() < RUN_LIMIT + Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        // An ordinary tool still gives its whole output.
        assert_eq!(run("sh", &["-c", "echo one; echo two"]), "one\ntwo\n");
    }

    #[test]
    fn arguments_with_spaces_are_quoted() {
        assert_eq!(
            join_args([
                r"C:\Program Files\nodejs\node.exe",
                r"C:\Users\Sam Lee\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js",
                "--model",
                "o3",
            ]),
            r#""C:\Program Files\nodejs\node.exe" "C:\Users\Sam Lee\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js" --model o3"#
        );
        assert_eq!(join_args(["claude", "--resume"]), "claude --resume");
        assert_eq!(join_args(Vec::<String>::new()), "");
        // Quotes and the backslashes before them, the Windows way.
        assert_eq!(join_args([r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(join_args([r"C:\My Dir\"]), r#""C:\My Dir\\""#);
        assert_eq!(join_args([r#"a\"b"#]), r#""a\\\"b""#);
        assert_eq!(join_args(["", "x"]), r#""" x"#);
    }

    #[test]
    fn powershell_encoding() {
        // From PowerShell's documentation: "dir" encodes to "ZABpAHIA".
        assert_eq!(encode_powershell("dir"), "ZABpAHIA");
        // Padding cases, checked against `base64` of the UTF-16LE bytes.
        assert_eq!(encode_powershell("a"), "YQA=");
        assert_eq!(encode_powershell("ab"), "YQBiAA==");
        assert_eq!(encode_powershell("'\"'"), "JwAiACcA");
    }

    #[test]
    fn windows_names() {
        assert_eq!(strip_exe("claude.exe"), "claude");
        assert_eq!(strip_exe("WindowsTerminal.EXE"), "WindowsTerminal");
        assert_eq!(strip_exe("zsh"), "zsh");
        assert_eq!(strip_exe(".exe"), ".exe");
    }

    #[test]
    fn ps_lines() {
        let args = HashMap::new();
        let p = parse_ps_line(
            "  2389     1 ??       01-01:17:31 /Applications/Visual Studio Code.app/Contents/MacOS/Electron",
            &args,
        )
        .unwrap();
        assert_eq!(p.pid, 2389);
        assert_eq!(p.tty, None);
        assert_eq!(p.name, "Electron");
        assert!(p.exe.contains("Visual Studio Code.app"));

        let p = parse_ps_line("22572 22280 ttys000 01:07 claude", &args).unwrap();
        assert_eq!(p.tty.as_deref(), Some("ttys000"));
        assert_eq!(p.elapsed, 67);
        assert!(parse_ps_line("garbage", &args).is_none());
    }

    /// Parsing a `ps` line only reads the text: it mustn't look the pid up
    /// on the running system. A line naming a live pid (here this test's
    /// own process) keeps the program the line says, whatever is really
    /// running under that pid. (It used to read /proc/<pid>/exe on Linux,
    /// so a test line could pick up some real process's path.)
    #[test]
    fn ps_line_ignores_the_live_process_with_that_pid() {
        let pid = std::process::id();
        let line = format!("{pid} 1 ?? 00:05 /fake/folder/prog");
        let p = parse_ps_line(&line, &HashMap::new()).unwrap();
        assert_eq!(p.exe, "/fake/folder/prog");
        assert_eq!(p.name, "prog");
    }
}

/// Property tests: instead of a few hand-picked examples, proptest makes
/// up hundreds of inputs (random text, and random but well-formed `ps`
/// lines) and checks rules that must hold for all of them. The main rule:
/// odd output from `ps` must never crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    /// One command-line word: no spaces.
    const WORD: &str = "[A-Za-z0-9._/-]{1,12}";

    /// Turn seconds back into ps's "[[dd-]hh:]mm:ss".
    fn etime(secs: u64) -> String {
        let (d, h, m, s) = (
            secs / 86400,
            secs % 86400 / 3600,
            secs % 3600 / 60,
            secs % 60,
        );
        match (d, h) {
            (0, 0) => format!("{m:02}:{s:02}"),
            (0, _) => format!("{h:02}:{m:02}:{s:02}"),
            _ => format!("{d}-{h:02}:{m:02}:{s:02}"),
        }
    }

    proptest! {
        #[test]
        fn etime_never_panics(s in any::<String>()) {
            let _ = parse_etime(&s);
        }

        /// Numbers far too big for a real run time give None, not a crash
        /// from arithmetic overflow.
        #[test]
        fn etime_survives_huge_numbers(d: u64, h: u64, m: u64, s: u64) {
            let _ = parse_etime(&format!("{d}-{h}:{m}:{s}"));
            let _ = parse_etime(&format!("{h}:{m}:{s}"));
            let _ = parse_etime(&format!("{m}:{s}"));
        }

        #[test]
        fn etime_round_trips(secs in 0u64..100 * 365 * 86400) {
            prop_assert_eq!(parse_etime(&etime(secs)), Some(secs));
        }

        #[test]
        fn ps_line_never_panics(line in any::<String>()) {
            let _ = parse_ps_line(&line, &HashMap::new());
        }

        /// A well-formed line comes back with the same pid, parent, tab,
        /// run time, program name and command line.
        #[test]
        fn ps_line_round_trips(
            pid in 1u32..,
            ppid: u32,
            tty in prop_oneof![Just("??".to_string()), "ttys[0-9]{3}", "pts/[0-9]{1,2}"],
            secs in 0u64..10 * 365 * 86400,
            words in prop::collection::vec(WORD, 1..4),
            pad in " {0,6}",
        ) {
            let comm = words.join(" ");
            let line = format!("{pad}{pid} {pad}{ppid} {tty} {} {comm}", etime(secs));
            let args = HashMap::from([(pid, "the command line".to_string())]);
            let p = parse_ps_line(&line, &args).expect("a well-formed line parses");
            prop_assert_eq!(p.pid, pid);
            prop_assert_eq!(p.ppid, ppid);
            prop_assert_eq!(p.tty, (tty != "??").then_some(tty));
            prop_assert_eq!(p.elapsed, secs);
            prop_assert_eq!(p.name.as_str(), comm.rsplit('/').next().unwrap());
            prop_assert_eq!(p.args.as_str(), "the command line");
        }

        /// A command line made by join_args splits back into exactly the
        /// same arguments, whatever is in them.
        #[test]
        fn joined_arguments_split_back_the_same(
            args in prop::collection::vec(
                prop_oneof![any::<String>(), r#"[a-z \\"]{0,8}"#],
                0..6,
            ),
        ) {
            prop_assert_eq!(crate::agents::words(&join_args(&args)), args);
        }

        /// Only a real ".exe" ending is taken off, and never more than that.
        #[test]
        fn strip_exe_only_removes_the_ending(name in any::<String>()) {
            let out = strip_exe(&name);
            prop_assert!(name.starts_with(&out));
            let removed = name.len() - out.len();
            prop_assert!(removed == 0 || (removed == 4 && name.to_ascii_lowercase().ends_with(".exe")));
        }

        /// What encode_powershell produces decodes back to the same script
        /// (checked with a small decoder written just for this test).
        #[test]
        fn powershell_encoding_round_trips(script in any::<String>()) {
            let enc = encode_powershell(&script);
            prop_assert_eq!(enc.len() % 4, 0);
            prop_assert_eq!(decode_powershell(&enc), script);
        }
    }

    /// Base64, then UTF-16 (little endian), back to text.
    fn decode_powershell(enc: &str) -> String {
        const B64: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bits = 0u32;
        let mut n = 0;
        let mut bytes = Vec::new();
        for c in enc.chars().filter(|c| *c != '=') {
            bits = bits << 6 | B64.find(c).expect("base64 letter") as u32;
            n += 6;
            if n >= 8 {
                n -= 8;
                bytes.push((bits >> n) as u8);
            }
        }
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        String::from_utf16(&units).expect("valid UTF-16")
    }
}
