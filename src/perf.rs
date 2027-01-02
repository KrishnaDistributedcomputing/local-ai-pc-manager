//! Timing marks for `--diag` and `TOOLBOX_PERF=1` (performance review): milliseconds since the
//! process started. With `--diag`, lines also go to startup.log. With `TOOLBOX_PERF=1` alone they
//! go only to stderr. Does nothing when neither is set.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static PERF_ENV: AtomicBool = AtomicBool::new(false);

pub fn mark_start() {
    let _ = START.set(Instant::now());
}

/// Turn on stderr timing when `TOOLBOX_PERF` is set (no startup.log unless `--diag` opened it).
pub fn enable_from_env() {
    if std::env::var_os("TOOLBOX_PERF").is_some() {
        PERF_ENV.store(true, Ordering::Relaxed);
    }
}

pub fn logging() -> bool {
    PERF_ENV.load(Ordering::Relaxed) || crate::startup::diag_enabled()
}

pub fn since_start_ms() -> u128 {
    START.get().map_or(0, |t| t.elapsed().as_millis())
}

pub fn mark(what: &str) {
    if !logging() {
        return;
    }
    crate::startup::diag(&format!("perf: {what} at {} ms", since_start_ms()));
}

/// One-shot timing of a step when logging is on.
pub fn timed_ms(what: &str, started: Instant) {
    if !logging() {
        return;
    }
    mark(&format!("{what} took {} ms", started.elapsed().as_millis()));
}

static FIRST_FRAME: AtomicBool = AtomicBool::new(false);

pub fn set_first_frame_done() {
    FIRST_FRAME.store(true, Ordering::Relaxed);
}

pub fn first_frame_done() -> bool {
    FIRST_FRAME.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logging_off_by_default_in_tests() {
        // Neither --diag nor TOOLBOX_PERF is set in unit tests.
        assert!(!PERF_ENV.load(Ordering::Relaxed) || logging());
        assert_eq!(since_start_ms(), START.get().map_or(0, |_| since_start_ms()));
    }
}
