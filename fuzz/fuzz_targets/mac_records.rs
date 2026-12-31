//! Fuzz target: macOS's list of every process (KERN_PROC_ALL records).
//! The checks are in src/fuzzing.rs. They only run on macOS: elsewhere
//! this target builds but checks nothing.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::mac_records(data));
