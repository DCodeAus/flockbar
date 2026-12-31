//! Fuzz target: flockbar:session/<pid> links and the registry's link command.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::session_link(data));
