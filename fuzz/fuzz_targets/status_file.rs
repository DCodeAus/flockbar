//! Fuzz target: Claude Code's status files (~/.claude/sessions/<pid>.json).
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::status_file(data));
