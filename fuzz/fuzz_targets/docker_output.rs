//! Fuzz target: `docker ps`, `docker top` and `docker inspect` output.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::docker_output(data));
