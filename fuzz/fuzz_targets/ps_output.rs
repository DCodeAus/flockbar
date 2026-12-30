//! Fuzz target: `ps` output and its elapsed-time format.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::ps_output(data));
