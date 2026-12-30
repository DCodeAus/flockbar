# 0002: Never read conversation content

- **Status:** Accepted
- **Date:** 2026-12-30

## Context

To show what each AI coding session is doing, Flockbar could read a lot:
Claude Code keeps conversation transcripts and key files on disk next to the
small status files it writes. The transcripts would tell us more, but they
hold people's code, prompts and sometimes secrets.

## Decision

To learn about sessions, Flockbar reads only the process list and the
small `.json` status files in `~/.claude/sessions` (a session's name, status
and folder). It never opens
conversation transcripts, `.key` files or any credentials.

## Why

- **Privacy.** What someone types to an AI tool is theirs. A monitoring tool
  has no business reading it.
- **Trust.** It's easy to explain, and easy to check in the code, that
  Flockbar only touches a few small files. "It reads your transcripts but
  doesn't keep them" is a much harder promise to believe.
- **Safe bug reports.** Because Flockbar never sees conversation content,
  `flockbar doctor` can't leak it. People can paste the doctor output into a
  public issue (with `--redact` to hide names and folders) without worrying.

## Consequences

- Some features are deliberately impossible, such as showing exactly what a
  session is working on, or summarising its last message.
- Telling whether a session has started sub-agents has to come from the
  process tree and status files only, never from the transcript.
- Busy and idle are only known for tools that write a status file (today,
  Claude Code). Other tools are listed, with `?` as their status.
- Reviewers should reject any change that opens files outside the sessions
  folder for this purpose. The pull request checklist and
  [SECURITY.md](../../SECURITY.md) both state the rule.
