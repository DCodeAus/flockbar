//! Helper agents: sessions that another session started.
//!
//! WHAT COUNTS AS A HELPER
//!   An AI tool process whose chain of parent processes leads back to
//!   another session, with no terminal or editor app in between. For
//!   example a Claude Code session that runs `claude -p "..."` or
//!   `codex exec "..."` through its shell, giving the chain
//!   Ghostty -> zsh -> claude (12) -> zsh -c -> claude (34).
//!   Here 34 is a helper of 12. Its `parent_pid` is 12.
//!
//! WHAT CAN'T BE SEEN
//!   Sub-agents that run inside the main program (Claude Code's own Task
//!   and agent tools, for example) have no process and no status file of
//!   their own, so they never show up. Their work is already included in
//!   the parent's CPU and memory. Helpers started in a separate tmux pane
//!   don't count either: tmux's server isn't a child of the session that
//!   asked for the pane, so the chain of parents doesn't lead back to it.
//!   Claude Code's status files don't say which session started which, so
//!   the process tree is the only reliable clue.
//!
//! WHY STOP AT AN APP
//!   If a session opens a new terminal or editor window and someone starts
//!   another agent in it, that agent lives in its own window and is its own
//!   session, not a helper. So the walk up stops at the first app.
//!
//! ORDER
//!   `order` puts each helper straight after its parent (and a helper's own
//!   helpers straight after it), so the table, the menu and `--json` all
//!   list them the same way.

use crate::procs::Proc;
use crate::Session;
use std::collections::{HashMap, HashSet};

/// For each session (by process id), the nearest other session above it
/// in the process tree, if any.
///
/// `sessions` is every session found on this computer, before any
/// `--agent` filter, so a helper of a Codex session is still known to be a
/// helper when only Claude Code is shown.
///
/// We take the nearest session, not the top one: a helper started by a
/// helper names the helper as its parent. `top_level` follows the chain
/// all the way up when that's what's wanted (jumping to a window).
pub fn find_parents(sessions: &[u32], by_pid: &HashMap<u32, &Proc>) -> HashMap<u32, u32> {
    let known: HashSet<u32> = sessions.iter().copied().collect();
    let mut out = HashMap::new();
    for &pid in sessions {
        let Some(p) = by_pid.get(&pid) else {
            continue;
        };
        let mut cur = by_pid.get(&p.ppid).copied();
        // How long the process one step down the chain has been running.
        let mut below = p.elapsed;
        let mut hops = 0;
        while let Some(q) = cur {
            hops += 1;
            // The same guards as host::find_host: pid 1 is the system's own
            // starter (the top), and a loop can't run forever.
            if hops > 64 || q.pid <= 1 || q.pid == pid {
                break;
            }
            // A parent must have started before its child, at every step
            // up the chain (the same rule as host::find_host). If it didn't,
            // the real parent has exited and its id was given to an
            // unrelated program, so stop rather than guess.
            if !crate::procs::could_be_parent(q, below) {
                break;
            }
            below = q.elapsed;
            if known.contains(&q.pid) {
                out.insert(pid, q.pid);
                break;
            }
            // A terminal or editor in between: this is its own session.
            if crate::host::is_app(q) {
                break;
            }
            cur = by_pid.get(&q.ppid).copied();
        }
    }
    out
}

/// Put each helper straight after its parent. Sessions without a parent in
/// the list (top-level ones, and helpers whose parent was filtered out by
/// `--agent`) keep their order; helpers keep their order among themselves.
pub fn order(sessions: Vec<Session>) -> Vec<Session> {
    let pids: HashSet<u32> = sessions.iter().map(|s| s.pid).collect();
    let mut kids: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut tops = Vec::new();
    for (i, s) in sessions.iter().enumerate() {
        match s.parent_pid.filter(|p| pids.contains(p) && *p != s.pid) {
            Some(p) => kids.entry(p).or_default().push(i),
            None => tops.push(i),
        }
    }
    let mut picked = Vec::with_capacity(sessions.len());
    let mut seen = HashSet::new();
    // Depth first: a parent, then each of its helpers with their helpers.
    let mut stack: Vec<usize> = tops.into_iter().rev().collect();
    while let Some(i) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        picked.push(i);
        if let Some(k) = kids.get(&sessions[i].pid) {
            stack.extend(k.iter().rev());
        }
    }
    // Anything left over is part of a loop of parents (process ids reused
    // at the worst moment). Keep it rather than lose a session.
    picked.extend((0..sessions.len()).filter(|i| !seen.contains(i)));

    let mut slots: Vec<Option<Session>> = sessions.into_iter().map(Some).collect();
    picked.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// How deep each session sits: 0 for a top-level session, 1 for its
/// helpers, 2 for their helpers, and so on. A helper whose parent isn't in
/// this list counts as top-level, so it's never drawn hanging under the
/// wrong row.
pub fn depths(sessions: &[Session]) -> Vec<usize> {
    let parent: HashMap<u32, Option<u32>> =
        sessions.iter().map(|s| (s.pid, s.parent_pid)).collect();
    sessions
        .iter()
        .map(|s| {
            let mut depth = 0;
            let mut cur = s.parent_pid;
            while let Some(p) = cur {
                // Stop at a parent we don't have, or on a loop.
                if depth >= sessions.len() {
                    break;
                }
                match parent.get(&p) {
                    Some(next) => {
                        depth += 1;
                        cur = *next;
                    }
                    None => break,
                }
            }
            depth
        })
        .collect()
}

/// The top-level session above `pid` in this list: the one whose window a
/// helper lives in. A session that isn't a helper is its own top level.
///
/// This builds a lookup table of the whole list each time, so code that
/// asks for every session's top level should build a `Tree` once instead.
pub fn top_level(sessions: &[Session], pid: u32) -> u32 {
    Tree::new(sessions).top_level(pid)
}

/// Which session started which, for one list of sessions, built once so
/// that asking for each session's top level stays quick however many
/// sessions there are. (Rebuilding the table for every session made
/// grouping and the menu slow down with the square of the session count.)
pub struct Tree {
    /// Each session's parent, by process id. If a process id appears twice
    /// (it can't on a real machine), the later session wins.
    parent: HashMap<u32, Option<u32>>,
    /// How many sessions the list had: the most steps a walk up can take,
    /// so a loop of parents can't keep it going forever.
    len: usize,
}

impl Tree {
    pub fn new(sessions: &[Session]) -> Tree {
        Tree {
            parent: sessions.iter().map(|s| (s.pid, s.parent_pid)).collect(),
            len: sessions.len(),
        }
    }

    /// The top-level session above `pid`: see the free function
    /// `top_level`, which gives the same answer.
    pub fn top_level(&self, pid: u32) -> u32 {
        let mut cur = pid;
        for _ in 0..self.len {
            match self.parent.get(&cur).copied().flatten() {
                Some(p) if self.parent.contains_key(&p) && p != cur => cur = p,
                _ => break,
            }
        }
        cur
    }
}

/// How many of these sessions are helpers drawn under a parent.
pub fn count(sessions: &[Session]) -> usize {
    depths(sessions).iter().filter(|d| **d > 0).count()
}

/// The words for a session count, with helpers mentioned only when there
/// are any: "3 sessions", "1 session", "5 sessions (2 helpers)".
pub fn session_words(sessions: &[Session]) -> String {
    let n = sessions.len();
    let mut out = format!("{n} {}", if n == 1 { "session" } else { "sessions" });
    match count(sessions) {
        0 => {}
        1 => out.push_str(" (1 helper)"),
        h => out.push_str(&format!(" ({h} helpers)")),
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::procs::fake;

    /// A process that has been running for `elapsed` seconds.
    fn proc(pid: u32, ppid: u32, exe: &str, elapsed: u64) -> Proc {
        let mut p = fake(pid, ppid, exe, exe);
        p.elapsed = elapsed;
        p
    }

    fn table(procs: &[Proc]) -> HashMap<u32, &Proc> {
        procs.iter().map(|p| (p.pid, p)).collect()
    }

    /// A bare session for ordering tests.
    pub(crate) fn session(pid: u32, parent: Option<u32>) -> Session {
        Session {
            pid,
            parent_pid: parent,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty".into(),
            tty: None,
            status: "idle".into(),
            name: format!("Task {pid}"),
            cwd: "/Users/sam/code/app".into(),
            project: "app".into(),
            project_dir: "/Users/sam/code/app".into(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Default::default(),
        }
    }

    #[test]
    fn helper_started_through_a_shell_is_found() {
        let procs = [
            proc(
                10,
                1,
                "/Applications/Ghostty.app/Contents/MacOS/ghostty",
                900,
            ),
            proc(11, 10, "zsh", 900),
            proc(12, 11, "claude", 800),
            proc(13, 12, "zsh", 60),
            proc(34, 13, "claude", 50),
            // A Codex run started by the helper: a helper of the helper.
            proc(35, 34, "codex", 10),
        ];
        let parents = find_parents(&[12, 34, 35], &table(&procs));
        assert_eq!(parents.get(&34), Some(&12));
        assert_eq!(parents.get(&35), Some(&34));
        assert_eq!(parents.get(&12), None);
    }

    #[test]
    fn separate_windows_are_not_helpers() {
        let procs = [
            proc(12, 1, "claude", 800),
            // The session opened a new terminal window, and someone started
            // another agent in it.
            proc(
                20,
                12,
                "/Applications/Ghostty.app/Contents/MacOS/ghostty",
                100,
            ),
            proc(21, 20, "zsh", 100),
            proc(22, 21, "claude", 90),
            // Two sessions side by side in the same app are not related.
            proc(30, 1, "konsole", 900),
            proc(31, 30, "bash", 900),
            proc(32, 31, "claude", 800),
            proc(33, 30, "bash", 700),
            proc(34, 33, "codex", 600),
        ];
        let parents = find_parents(&[12, 22, 32, 34], &table(&procs));
        assert!(parents.is_empty(), "{parents:?}");
    }

    #[test]
    fn a_reused_id_higher_up_the_chain_breaks_it() {
        let procs = [
            // 12 is an old session. Its shell 13 exited and the id went
            // to a newer shell, which looks like the parent of 20's shell.
            proc(12, 1, "claude", 900),
            proc(13, 12, "zsh", 100),
            proc(14, 13, "zsh", 500),
            proc(20, 14, "claude", 50),
        ];
        let parents = find_parents(&[12, 20], &table(&procs));
        assert!(parents.is_empty(), "{parents:?}");
    }

    #[test]
    fn reused_process_ids_and_loops_are_not_parents() {
        let procs = [
            // 12's real parent exited and its id went to a newer claude.
            proc(5, 1, "claude", 10),
            proc(12, 5, "claude", 800),
            // Two processes that claim each other as parent.
            proc(40, 41, "claude", 100),
            proc(41, 40, "zsh", 100),
        ];
        let parents = find_parents(&[5, 12, 40], &table(&procs));
        assert!(parents.is_empty(), "{parents:?}");
    }

    #[test]
    fn helpers_follow_their_parent() {
        let s = vec![
            session(34, Some(12)),
            session(50, None),
            session(35, Some(34)),
            session(12, None),
            session(36, Some(12)),
        ];
        let ordered = order(s);
        let pids: Vec<u32> = ordered.iter().map(|s| s.pid).collect();
        assert_eq!(pids, [50, 12, 34, 35, 36]);
        assert_eq!(depths(&ordered), [0, 0, 1, 2, 1]);
        assert_eq!(top_level(&ordered, 35), 12);
        assert_eq!(top_level(&ordered, 50), 50);
        assert_eq!(count(&ordered), 3);
        assert_eq!(session_words(&ordered), "5 sessions (3 helpers)");
    }

    #[test]
    fn helper_without_its_parent_is_top_level() {
        // The parent was left out (e.g. `--agent codex`).
        let s = order(vec![session(34, Some(12)), session(50, None)]);
        assert_eq!(depths(&s), [0, 0]);
        assert_eq!(top_level(&s, 34), 34);
        assert_eq!(session_words(&s), "2 sessions");
        assert_eq!(session_words(&s[..1]), "1 session");
    }

    #[test]
    fn a_loop_of_parents_loses_nothing() {
        let s = order(vec![session(1, Some(2)), session(2, Some(1))]);
        assert_eq!(s.len(), 2);
        let _ = depths(&s);
        let _ = top_level(&s, 1);
    }
}

/// Property tests: any process table, however odd, is handled without
/// panicking, and ordering never adds or loses a session.
#[cfg(test)]
mod props {
    use super::tests::session;
    use super::*;
    use crate::procs::fake;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn find_parents_never_panics(rows in prop::collection::vec((0u32..20, 0u32..20, 0u64..5), 0..20)) {
            let procs: Vec<Proc> = rows.iter().map(|(pid, ppid, el)| {
                let mut p = fake(*pid, *ppid, "claude", "claude");
                p.elapsed = *el;
                p
            }).collect();
            let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
            let pids: Vec<u32> = procs.iter().map(|p| p.pid).collect();
            let parents = find_parents(&pids, &by_pid);
            for (child, parent) in parents {
                prop_assert_ne!(child, parent);
            }
        }

        #[test]
        fn order_keeps_every_session(rows in prop::collection::vec((0u32..12, proptest::option::of(0u32..12)), 0..12)) {
            let s: Vec<Session> = rows.iter().map(|(pid, parent)| session(*pid, *parent)).collect();
            let mut before: Vec<u32> = s.iter().map(|x| x.pid).collect();
            let ordered = order(s);
            let mut after: Vec<u32> = ordered.iter().map(|x| x.pid).collect();
            before.sort();
            after.sort();
            prop_assert_eq!(before, after);
            let _ = depths(&ordered);
            let _ = session_words(&ordered);
        }
    }
}
