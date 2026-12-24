//! Find which process owns a window (v0.14.0), inspired by the Process Explorer "Find Window's
//! Process" target. The user starts the picker, clicks any window, and Procwell reports the
//! window title, class and owning process. Read-only, no admin.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub pid: u32,
    pub title: String,
    pub class: String,
    /// True when the click landed on Procwell itself (ignored, the picker keeps waiting).
    pub own: bool,
}

/// Mouse and Escape key state, used to notice the next click.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub left_down: bool,
    pub escape_down: bool,
}

#[cfg(windows)]
pub fn input() -> Input {
    crate::winfind_win::input()
}

#[cfg(windows)]
pub fn window_under_cursor() -> Option<Hit> {
    crate::winfind_win::window_under_cursor()
}

#[cfg(not(windows))]
pub fn window_under_cursor() -> Option<Hit> {
    Some(Hit { pid: 9880, title: "main.rs - Visual Studio Code".into(), class: "Chrome_WidgetWin_1".into(), own: false })
}

/// State of the picker while it waits for a click.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Picker {
    pub active: bool,
    /// The mouse button must be released once before a click counts, so the click on the
    /// "Find window's process" button itself is not taken as the answer.
    armed: bool,
}

pub enum Step {
    Waiting,
    Cancelled,
    Picked(Hit),
}

impl Picker {
    pub fn start(&mut self) {
        self.active = true;
        self.armed = false;
    }

    pub fn cancel(&mut self) {
        self.active = false;
    }

    pub fn step(&mut self, i: Input, hit: impl FnOnce() -> Option<Hit>) -> Step {
        if !self.active {
            return Step::Waiting;
        }
        if i.escape_down {
            self.active = false;
            return Step::Cancelled;
        }
        if !i.left_down {
            self.armed = true;
            return Step::Waiting;
        }
        if !self.armed {
            return Step::Waiting;
        }
        match hit() {
            Some(h) if h.own => Step::Waiting,
            Some(h) => {
                self.active = false;
                Step::Picked(h)
            }
            None => Step::Waiting,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit() -> Option<Hit> {
        Some(Hit { pid: 42, title: "t".into(), class: "c".into(), own: false })
    }

    #[test]
    fn picker_ignores_the_starting_click_and_honours_escape() {
        let mut p = Picker::default();
        p.start();
        // Still holding the button from clicking "start".
        assert!(matches!(p.step(Input { left_down: true, escape_down: false }, hit), Step::Waiting));
        assert!(matches!(p.step(Input::default(), hit), Step::Waiting));
        match p.step(Input { left_down: true, escape_down: false }, hit) {
            Step::Picked(h) => assert_eq!(h.pid, 42),
            _ => panic!("expected a pick"),
        }
        assert!(!p.active);

        p.start();
        p.step(Input::default(), hit);
        assert!(matches!(p.step(Input { left_down: false, escape_down: true }, hit), Step::Cancelled));
    }

    #[test]
    fn clicking_procwell_keeps_waiting() {
        let mut p = Picker::default();
        p.start();
        p.step(Input::default(), hit);
        let own = || Some(Hit { pid: 1, title: String::new(), class: String::new(), own: true });
        assert!(matches!(p.step(Input { left_down: true, escape_down: false }, own), Step::Waiting));
        assert!(p.active);
    }
}
