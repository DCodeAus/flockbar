//! Fuzz target: Linux's /proc stat, uptime and cmdline files.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::linux_proc(data));
