## What changed and why

<!-- A sentence or two. Link the issue if there is one, e.g. "Fixes #23". -->

## How I tested it

<!-- Which system(s) you tried it on (macOS / Linux / Windows, and version),
     and what you did: commands run, what you clicked, what you saw. -->

## Checklist

- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --locked --all-targets -- -D warnings` passes
- [ ] `cargo clippy --locked --all-targets --features menubar -- -D warnings` passes (if I touched the menu bar / tray app)
- [ ] `cargo test --locked` passes, and new parsing or logic has tests
- [ ] The smoke test passes (`sh scripts/smoke-test.sh target/release/flockbar`, or `scripts/smoke-test.ps1` on Windows)
- [ ] Scripts I changed pass ShellCheck / PSScriptAnalyzer
- [ ] Twins kept in step: if I changed `install.sh` or `smoke-test.sh`, I changed its `.ps1` twin the same way (and the other way round)
- [ ] New code and scripts have plain-English comments (file header; script header sections)
- [ ] README, docs/HOW-IT-WORKS.md and SECURITY.md updated if behaviour changed, and `sh scripts/check-docs.sh` passes
- [ ] Added a line under Unreleased in CHANGELOG.md (if users will notice the change)
- [ ] No reading of `.key` files or conversation content; other programs only via `procs::run`; network only to 127.0.0.1
