//! Timing marks for `--diag` (v0.14.0 performance review): milliseconds since the process
//! started, written to startup.log. Does nothing unless `--diag` opened the log.

use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

pub fn mark_start() {
    let _ = START.set(Instant::now());
}

pub fn since_start_ms() -> u128 {
    START.get().map_or(0, |t| t.elapsed().as_millis())
}

pub fn mark(what: &str) {
    crate::startup::diag(&format!("perf: {what} at {} ms", since_start_ms()));
}
