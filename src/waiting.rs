//! Noticing when an agent has finished and is waiting for you.
//!
//! WHAT IT DOES
//!   Each refresh, compare every session's status with the last one seen.
//!   A session that was "busy" (Claude working) and is now "idle" (waiting
//!   for your reply) has just finished a turn: that's the moment to tell you.
//!   A session that goes "waiting" (newer Claude Code versions: it's
//!   blocked on you mid-turn, at a permission prompt, say) is told about
//!   straight away, once; it can tell you again only after it has left
//!   "waiting" (gone busy or idle).
//!
//! WHY THE MINIMUM
//!   If a session was only busy for a few seconds, you were almost certainly
//!   still looking at it, so a notification would just be noise. Only turns
//!   that took at least `min_busy_secs` count.
//!
//! WHICH TOOLS
//!   Only Claude Code reports busy/idle/waiting (see sessions.rs), so only
//!   Claude Code sessions can trigger this. Other tools show "?" and never do.
//!
//! A VERY QUICK FLIP CAN BE MISSED (BY DESIGN)
//!   This only sees the status at each refresh (every few seconds). If a
//!   session finishes and you (or a script) start the next turn before the
//!   next look, it reads "busy" both times and no notification is sent.
//!   That's fine: you were clearly already there. Its "busy since" time
//!   carries over, so the next finish counts from the first turn. (A
//!   possible future improvement: Claude Code's status file also has a
//!   `statusUpdatedAt` field, which looks like it records when the status
//!   last changed. If it does, a changed time with "busy" both times would
//!   show a turn was missed. It's an internal, undocumented field, so it
//!   isn't read today.)
//!
//! HELPERS DON'T WAIT FOR YOU
//!   A helper agent (a session started by another session, see helpers.rs)
//!   reports back to the session that started it, not to you. So helpers
//!   never trigger a notification; only top-level sessions do. A helper
//!   whose parent isn't listed (it has exited) counts as top-level.

use crate::Session;
use std::collections::HashMap;

/// Remembers, per session, when it started being busy.
pub struct Watcher {
    /// Session -> the time (seconds) it was first seen busy, for sessions
    /// busy right now. Keyed by Claude's session id when known (so a reused
    /// process id can't be mistaken for the old session), else by pid.
    busy_since: HashMap<String, u64>,
    /// Sessions already told about for being "waiting", so a session that
    /// stays waiting isn't announced at every refresh.
    told_waiting: std::collections::HashSet<String>,
    min_busy_secs: u64,
}

impl Watcher {
    pub fn new(min_busy_secs: u64) -> Self {
        Watcher {
            busy_since: HashMap::new(),
            told_waiting: std::collections::HashSet::new(),
            min_busy_secs,
        }
    }

    /// Feed in the latest sessions (at time `now`, in seconds, from a clock
    /// that only goes forward). Returns the sessions that have just gone
    /// from busy to idle after working for at least the minimum time, and
    /// those that have just started waiting for you (no minimum: they're
    /// stuck until you answer).
    pub fn update(&mut self, sessions: &[Session], now: u64) -> Vec<Session> {
        let mut finished = Vec::new();
        // Helpers are skipped (see the note at the top). A helper whose
        // parent isn't in the list (hidden, or it has exited) counts as
        // top-level, the same rule the table and menu use.
        let depths = crate::helpers::depths(sessions);
        for (s, depth) in sessions.iter().zip(depths) {
            let key = key(s);
            if depth > 0 {
                // Forget any turn it started while it was top-level, so it
                // can't send a stale notification if it becomes top-level
                // again later.
                self.busy_since.remove(&key);
                self.told_waiting.remove(&key);
                continue;
            }
            match s.status.as_str() {
                crate::menu_layout::WAITING => {
                    // Its turn isn't over (it carries on once you answer),
                    // so its "busy since" time is kept.
                    let first_look = self.told_waiting.insert(key);
                    if first_look {
                        finished.push(s.clone());
                    }
                }
                "busy" => {
                    self.told_waiting.remove(&key);
                    self.busy_since.entry(key).or_insert(now);
                }
                "idle" => {
                    self.told_waiting.remove(&key);
                    if let Some(since) = self.busy_since.remove(&key) {
                        if now.saturating_sub(since) >= self.min_busy_secs {
                            finished.push(s.clone());
                        }
                    }
                }
                // Unknown status (e.g. the status file was mid-write): keep
                // what we know, so one bad read doesn't lose a long turn
                // (or announce a waiting session twice).
                _ => {}
            }
        }
        // Sessions that have gone away entirely: forget them.
        let live: Vec<String> = sessions.iter().map(key).collect();
        self.busy_since.retain(|k, _| live.contains(k));
        self.told_waiting.retain(|k| live.contains(k));
        finished
    }
}

/// Which session this is, for remembering it between refreshes.
pub fn key(s: &Session) -> String {
    if s.session_id.is_empty() {
        format!("pid:{}", s.pid)
    } else {
        s.session_id.clone()
    }
}

/// The notification's wording, e.g.
/// title "Add login page is waiting for you",
/// body  "Claude Code in Ghostty · ~/code/my-app".
pub fn message(s: &Session) -> (String, String) {
    let who = if s.name.is_empty() {
        s.agent_name.clone()
    } else {
        s.name.clone()
    };
    let app = s.app.split(" / ").next().unwrap_or(&s.app);
    // The name, app and folder come from outside, so the finished text is
    // cleaned of control characters before it's shown (see text.rs).
    let clean = |t: String| crate::text::safe_text(&t).into_owned();
    (
        clean(format!("{who} is waiting for you")),
        // "Claude Code in Ghostty · ~/code/app", or without the app when it
        // couldn't be worked out (e.g. an agent started by a script).
        clean(if app.is_empty() || app == "unknown" {
            format!("{} · {}", s.agent_name, crate::table::tilde(&s.cwd))
        } else {
            format!(
                "{} in {app} · {}",
                s.agent_name,
                crate::table::tilde(&s.cwd)
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(pid: u32, status: &str) -> Session {
        Session {
            pid,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty".into(),
            tty: None,
            status: status.into(),
            name: "Add login page".into(),
            cwd: "/tmp/my-app".into(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            project: String::new(),
            project_dir: String::new(),
            host: Default::default(),
        }
    }

    #[test]
    fn long_turn_then_idle_notifies_once() {
        let mut w = Watcher::new(20);
        assert!(w.update(&[session(1, "busy")], 100).is_empty());
        assert!(w.update(&[session(1, "busy")], 110).is_empty());
        let done = w.update(&[session(1, "idle")], 130);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].pid, 1);
        // Still idle on the next refresh: no second notification.
        assert!(w.update(&[session(1, "idle")], 133).is_empty());
    }

    #[test]
    fn waiting_notifies_at_once_and_only_once_until_it_leaves() {
        let mut w = Watcher::new(20);
        w.update(&[session(1, "busy")], 100);
        // Blocked on you after 2 seconds: no minimum for this.
        assert_eq!(w.update(&[session(1, "waiting")], 102).len(), 1);
        // Still waiting, or one unreadable look: not again.
        assert!(w.update(&[session(1, "waiting")], 105).is_empty());
        assert!(w.update(&[session(1, "?")], 108).is_empty());
        assert!(w.update(&[session(1, "waiting")], 111).is_empty());
        // Answered, then blocked again: a new notification.
        assert!(w.update(&[session(1, "busy")], 114).is_empty());
        assert_eq!(w.update(&[session(1, "waiting")], 117).len(), 1);
        // The turn (busy since 100) still counts when it finally ends.
        assert!(w.update(&[session(1, "busy")], 120).is_empty());
        assert_eq!(w.update(&[session(1, "idle")], 130).len(), 1);
    }

    #[test]
    fn a_waiting_helper_doesnt_notify() {
        let mut w = Watcher::new(20);
        let mut helper = session(34, "waiting");
        helper.parent_pid = Some(12);
        assert!(w.update(&[session(12, "busy"), helper], 100).is_empty());
    }

    #[test]
    fn short_turn_is_ignored() {
        let mut w = Watcher::new(20);
        w.update(&[session(1, "busy")], 100);
        assert!(w.update(&[session(1, "idle")], 105).is_empty());
    }

    #[test]
    fn already_idle_at_start_does_nothing() {
        let mut w = Watcher::new(20);
        assert!(w.update(&[session(1, "idle")], 100).is_empty());
    }

    #[test]
    fn one_unreadable_status_mid_turn_doesnt_lose_the_turn() {
        let mut w = Watcher::new(20);
        w.update(&[session(2, "busy")], 100);
        w.update(&[session(2, "?")], 150); // status file read mid-write
        assert_eq!(w.update(&[session(2, "idle")], 160).len(), 1);
    }

    #[test]
    fn a_reused_pid_with_a_new_session_id_is_a_new_session() {
        let mut w = Watcher::new(20);
        let mut old = session(7, "busy");
        old.session_id = "aaa".into();
        w.update(&[old], 100);
        let mut new = session(7, "idle");
        new.session_id = "bbb".into();
        assert!(w.update(&[new], 200).is_empty());
    }

    #[test]
    fn closed_sessions_are_forgotten() {
        let mut w = Watcher::new(20);
        w.update(&[session(1, "busy")], 100);
        w.update(&[], 110); // session 1 closed
                            // A new session that happens to reuse pid 1 starts idle: no ping.
        assert!(w.update(&[session(1, "idle")], 200).is_empty());
    }

    #[test]
    fn helpers_never_say_they_are_waiting() {
        let mut w = Watcher::new(20);
        let mut helper = session(34, "busy");
        helper.parent_pid = Some(12);
        let parent = session(12, "busy");
        w.update(&[parent.clone(), helper.clone()], 100);
        helper.status = "idle".into();
        // The helper finished a long turn: no notification for it.
        assert!(w.update(&[parent.clone(), helper.clone()], 200).is_empty());
        // The parent finishing still notifies.
        let mut parent = parent;
        parent.status = "idle".into();
        let done = w.update(&[parent, helper], 210);
        assert_eq!(done.iter().map(|s| s.pid).collect::<Vec<_>>(), [12]);
    }

    #[test]
    fn a_turn_from_before_it_became_a_helper_is_forgotten() {
        let mut w = Watcher::new(20);
        let parent = session(12, "idle");
        let mut s = session(34, "busy");
        // Busy while top-level (its parent wasn't listed yet)...
        w.update(&[s.clone()], 100);
        // ...then shown as a helper for a while...
        s.parent_pid = Some(12);
        w.update(&[parent.clone(), s.clone()], 110);
        // ...then top-level again and idle: that old turn doesn't count.
        s.status = "idle".into();
        assert!(w.update(&[s], 200).is_empty());
    }

    #[test]
    fn a_helper_whose_parent_is_gone_counts_as_top_level() {
        let mut w = Watcher::new(20);
        let mut s = session(34, "busy");
        s.parent_pid = Some(12); // 12 isn't in the list
        w.update(&[s.clone()], 100);
        s.status = "idle".into();
        assert_eq!(w.update(&[s], 200).len(), 1);
    }

    #[test]
    fn wording_leaves_out_an_unknown_app() {
        let mut s = session(1, "idle");
        s.app = "unknown".into();
        let (_, body) = message(&s);
        assert!(body.starts_with("Claude Code · "), "got {body}");
    }

    #[test]
    fn wording() {
        let (title, body) = message(&session(1, "idle"));
        assert_eq!(title, "Add login page is waiting for you");
        assert!(body.starts_with("Claude Code in Ghostty · "));
    }

    #[test]
    fn control_characters_never_reach_a_notification() {
        let mut s = session(1, "idle");
        s.name = "x\u{1b}]0;pwned\u{7}".into();
        s.app = "Evil\u{9b}2J".into();
        s.cwd = "/tmp/\u{202e}gpj.exe".into();
        let (title, body) = message(&s);
        assert_eq!(title, "x?]0;pwned? is waiting for you");
        assert!(!body.contains(['\u{1b}', '\u{9b}', '\u{202e}']), "{body:?}");
    }
}

/// Property tests: proptest makes up hundreds of random histories
/// (sessions appearing, going busy, waiting, idle, unreadable and away, at
/// random times) and checks the watcher against a simple model of the
/// rules: a notification exactly when a session that was busy for at least
/// the minimum time goes idle (time spent waiting counts as part of the
/// turn), or when a session starts waiting and hasn't already been told
/// about since it last left "waiting"; never otherwise.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;
    use std::collections::{HashMap, HashSet};

    fn session(pid: u32, id: &str, status: &str) -> Session {
        Session {
            pid,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: String::new(),
            tty: None,
            status: status.into(),
            name: String::new(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: id.into(),
            usage: Default::default(),
            host: Default::default(),
        }
    }

    /// One refresh: seconds since the last one, and what each of three
    /// sessions looks like (None = not running).
    fn refresh() -> impl Strategy<Value = (u64, [Option<&'static str>; 3])> {
        let status = proptest::option::of(prop_oneof![
            Just("busy"),
            Just("idle"),
            Just("waiting"),
            Just("?")
        ]);
        (0u64..40, [status.clone(), status.clone(), status])
    }

    proptest! {
        #[test]
        fn notifies_exactly_when_a_long_turn_ends(
            min in 0u64..60,
            history in prop::collection::vec(refresh(), 0..30),
        ) {
            // Sessions 0 and 1 have Claude session ids; session 2 is known
            // only by its pid.
            let ids = ["s-0", "s-1", ""];
            let mut w = Watcher::new(min);
            // The model: when each session (by index) was first seen busy,
            // and which ones have been told about for waiting.
            let mut since: HashMap<usize, u64> = HashMap::new();
            let mut told: HashSet<usize> = HashSet::new();
            let mut now = 1_000;
            for (step, statuses) in history {
                now += step;
                let sessions: Vec<Session> = statuses
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.map(|s| session(100 + i as u32, ids[i], s)))
                    .collect();
                let mut want: Vec<u32> = Vec::new();
                for (i, s) in statuses.iter().enumerate() {
                    match s {
                        None => { since.remove(&i); told.remove(&i); }
                        // Once per stretch of waiting; the turn's start
                        // time is kept, as the turn isn't over.
                        Some("waiting") => {
                            let first_look = told.insert(i);
                            if first_look { want.push(100 + i as u32); }
                        }
                        Some("busy") => { told.remove(&i); since.entry(i).or_insert(now); }
                        Some("idle") => {
                            told.remove(&i);
                            if let Some(t) = since.remove(&i) {
                                if now - t >= min { want.push(100 + i as u32); }
                            }
                        }
                        _ => {}
                    }
                }
                let got: Vec<u32> = w.update(&sessions, now).iter().map(|s| s.pid).collect();
                prop_assert_eq!(got, want);
            }
        }
    }
}
