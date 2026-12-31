//! Fuzz target: a process's command line on macOS (KERN_PROCARGS2).
//! The checks are in src/fuzzing.rs. They only run on macOS: elsewhere
//! this target builds but checks nothing.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::mac_procargs(data));
