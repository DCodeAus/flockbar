# 0004: An opt-in, local-only timeline of agent activity

- **Status:** Proposed
- **Date:** 2026-12-30

## Context

People asked for a look back at their day: which agents were busy, for how
long, and how long each one sat waiting for a reply. Until now Flockbar
wrote nothing about sessions to disk; it showed what's running right now and
forgot it. A daily summary needs some record of the past, and any record of
what someone worked on is personal.

## Decision

The menu bar / tray app can keep a timeline, but only if you tick
**Settings › Keep a timeline of agent activity**. It's off by default.
Each line records only:

- the time of a change (started, busy, idle, ended);
- a session key (Claude Code's session id, or the process ID);
- the tool's name, the session's name (already shown in the menu) and the
  project folder's name (not its full path).

Never conversation content, prompts or file contents. The files stay on this
computer, one per day, readable only by you, and are deleted after 14 days.

Claude Code may make up a session's name from the conversation, so a stored
name can hint at what that session was about. The timeline stores the same
names the menu shows, and **Clear timeline** removes them.

## Why

- **Off unless asked for.** Most people only want the live view. Keeping a
  history nobody asked for would break the trust Flockbar relies on.
- **The least that answers the question.** Busy and waiting times only need
  the moments a session changed state. Names are there so the summary means
  something, and they're ones the menu already shows.
- **Still no conversation content.** This doesn't change
  [0002](0002-no-conversation-content.md): the timeline is built from what
  Flockbar already sees, and the only files it opens are its own.
- **Still local.** Nothing is sent anywhere, so
  [0003](0003-local-only.md) is unchanged. There's no sync and no export
  beyond `flockbar today --json`, which prints to your own terminal.
- **Simple, crash-safe files.** Lines are only ever added to the end of a
  file (the append-only log of Designing Data-Intensive Applications,
  chapter 3), each in one write, and the reader skips a broken line. The
  totals are worked out when read, never stored, so there's nothing to get
  out of step.

## Trade-offs

- **Approximate times.** The app looks every few seconds and only Claude Code
  reports busy and idle, so other tools show up with no turns. If the app
  quits or crashes, open sessions are counted up to the last thing it
  recorded (and `flockbar today` does the same when the app isn't running).
  A turn that runs past midnight counts in both days, and a session that's
  busy while the app restarts counts one extra turn. Waiting time starts
  again at midnight and after an app restart, since the timeline can't tell
  whether a session that was idle then was waiting for you.
- **Only while the app runs.** The command-line tool never records (it
  doesn't run all day), so nothing is recorded while the menu bar / tray app
  is closed.
- **Helper agents are left out.** They report to the session that started
  them, so "waited for you" means nothing for them.
- **One more library.** Working out your local day needs the computer's time
  zone, which Rust's standard library can't tell us. We added `jiff`
  rather than writing our own platform code for it. On macOS and Linux it
  reads the system's time zone files; on Windows, which has none, it brings
  its own copy of the time zone database.
- **Files outlive the setting.** Unticking stops recording but keeps the
  files, so you can still run `flockbar today`. **Clear timeline** deletes
  them; so does `flockbar uninstall` when it also removes the tray app
  (Linux and Windows). On macOS, where the menu bar app is a separate app,
  uninstalling the command says where the files are instead.

## Alternatives considered

- **On by default.** Rejected: a record of your day should be something you
  choose.
- **A database (such as SQLite).** More to trust and more to go wrong, for
  a few hundred lines a day.
- **Storing totals instead of events.** Smaller, but a crash mid-update
  could corrupt them, and changing how totals are worked out would need the
  old data again.
- **Recording from the command line too.** It only runs for a moment (or in
  `--watch`), so it would leave gaps and could double-record alongside the
  app.
