# 0003: Talk only to this computer

- **Status:** Accepted
- **Date:** 2026-12-30

## Context

Flockbar shows which models local model servers (LM Studio, Ollama,
llama.cpp) have loaded, and the only way to find out is to ask them over
the network. Many apps also phone home for usage statistics or to check for
updates. Flockbar sees every AI session on the machine, so anything it sent
out would be sensitive.

## Decision

Flockbar's only network connections are to `127.0.0.1` (this computer), to
model servers that are already running, with short time limits and a cap on
the size of the reply. There is no telemetry, no crash reporting and no
update check.

## Why

- **Nothing to leak.** If nothing leaves the computer, session names,
  folders and process details can't end up anywhere else.
- **Easy to verify.** A network monitor, or a quick read of `src/models.rs`,
  shows the whole story.
- **It never hangs.** Short time limits mean a stuck or slow local server
  can't freeze the menu bar app.
- **Works offline,** on a plane or on a locked-down work network.

## Consequences

- There are no usage numbers. We learn how Flockbar is used only from issues
  and discussions.
- No built-in update check. People update through Homebrew, by re-running
  the install command, or by downloading the latest release.
- Model servers on another machine on the network aren't shown.
- A local port is only asked if the model server Flockbar found (or a
  process it started) is what's listening on it, so another program on
  the computer can't answer in its place. When the owner can't be
  checked, the models are shown as unknown rather than asked.
- Any change that adds a connection to anywhere other than `127.0.0.1` needs
  a new decision record replacing this one, plus updates to
  [SECURITY.md](../../SECURITY.md) and the README's Privacy section.
