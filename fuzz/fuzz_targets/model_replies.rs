//! Fuzz target: Local model servers' replies (Ollama, LM Studio, llama.cpp) and their command lines.
//! The checks are in src/fuzzing.rs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| flockbar::fuzzing::model_replies(data));
