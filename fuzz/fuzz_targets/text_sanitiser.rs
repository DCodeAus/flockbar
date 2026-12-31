//! Fuzz target: safe_text, which cleans control characters out of text before it's shown.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::text_sanitiser(data));
