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

static FIRST_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_first_frame_done() {
    FIRST_FRAME.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn first_frame_done() -> bool {
    FIRST_FRAME.load(std::sync::atomic::Ordering::Relaxed)
}
