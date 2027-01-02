//! How often the app wakes up (v0.9.7). Measured on a real PC, an idle Dashboard cost about 15% of
//! one core in the window thread and 5% in the sampler, because the window was repainted dozens of
//! times a second (spinners, 0.6 s gauge animations) and every process on the PC was re-read every
//! 2 seconds, even with the window minimized or in the background.
//!
//! The rule now: live numbers (2 s) only while a page that shows them is in front and the window
//! is visible and focused. Otherwise the app takes one reading every 10 seconds, which is all the
//! usage history and the self-healing checks need. The UI thread publishes the state here each
//! frame; the background threads only read it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Refresh period while a live page is in front.
pub const LIVE_EVERY: Duration = Duration::from_secs(2);
/// Refresh period in every other case (page without live numbers, minimized, in the background).
pub const IDLE_EVERY: Duration = Duration::from_secs(10);
/// Frames per second for a spinner. egui's own spinner asks for a repaint every frame (60 fps).
pub const SPINNER_FPS: u64 = 12;

static LIVE: AtomicBool = AtomicBool::new(true);
static DISK_IO: AtomicBool = AtomicBool::new(false);
static CREATION: AtomicBool = AtomicBool::new(false);

/// What the UI thread sees this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct View {
    /// A page with live numbers is in front (Dashboard, Processes, System Monitor).
    pub live_page: bool,
    pub minimized: bool,
    pub focused: bool,
    pub processes_page: bool,
}

impl View {
    /// True when numbers on screen should move every couple of seconds.
    pub fn live(self) -> bool {
        self.live_page && !self.minimized && self.focused
    }
}

/// Published by the UI thread once per frame. Returns true when the app just became live again,
/// so the caller can ask for a fresh reading at once instead of waiting out a slow period.
pub fn publish(v: View) -> bool {
    let was = LIVE.swap(v.live(), Ordering::Relaxed);
    DISK_IO.store(v.processes_page && v.live(), Ordering::Relaxed);
    // Creation FILETIMEs are only needed for the process tree (and are expensive: one OpenProcess
    // per new PID). Skip them on Dashboard / System Monitor so the first snapshot arrives sooner.
    CREATION.store(v.processes_page && !v.minimized, Ordering::Relaxed);
    !was && v.live()
}

pub fn live() -> bool {
    LIVE.load(Ordering::Relaxed)
}

/// Time between two process/system readings.
pub fn sample_every() -> Duration {
    if live() {
        LIVE_EVERY
    } else {
        IDLE_EVERY
    }
}

/// The per-process disk counters cost a handle per process; only the Processes page shows them.
pub fn wants_disk_io() -> bool {
    DISK_IO.load(Ordering::Relaxed)
}

/// Per-PID `GetProcessTimes` stamps for the process tree. Off until the Processes page is open.
pub fn wants_creation_stamps() -> bool {
    CREATION.load(Ordering::Relaxed)
}

/// The time shown by a spinner, in whole frames of `SPINNER_FPS`, so that it changes (and repaints)
/// only that often.
pub fn spinner_step(time: f64) -> u64 {
    (time.max(0.0) * SPINNER_FPS as f64) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_needs_a_live_page_a_visible_focused_window() {
        let v = View { live_page: true, minimized: false, focused: true, ..View::default() };
        assert!(v.live());
        assert!(!View { live_page: false, ..v }.live());
        assert!(!View { minimized: true, ..v }.live());
        assert!(!View { focused: false, ..v }.live());
    }

    #[test]
    fn creation_stamps_only_while_processes_page_is_open_and_not_minimized() {
        let _ = publish(View { processes_page: true, minimized: false, ..View::default() });
        assert!(wants_creation_stamps());
        let _ = publish(View { processes_page: true, minimized: true, ..View::default() });
        assert!(!wants_creation_stamps());
        let _ = publish(View { processes_page: false, minimized: false, live_page: true, focused: true });
        assert!(!wants_creation_stamps());
    }

    #[test]
    fn spinner_runs_at_twelve_steps_a_second() {
        assert_eq!(spinner_step(0.0), 0);
        assert_eq!(spinner_step(0.08), 0);
        assert_eq!(spinner_step(0.084), 1);
        assert_eq!(spinner_step(2.5), 30);
        assert_eq!(spinner_step(-3.0), 0);
        assert!(LIVE_EVERY < IDLE_EVERY);
    }
}
