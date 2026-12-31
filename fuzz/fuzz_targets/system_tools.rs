//! Fuzz target: macOS tools' output: `ioreg` (GPU use) and `pmset` (battery, heat).
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::system_tools(data));
