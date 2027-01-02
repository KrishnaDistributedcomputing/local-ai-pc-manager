//! Security check types, scan orchestration and scoring (platform independent).
//! The checks themselves live in `sec_win` (Windows) or `sec_demo` (other platforms, sample data).

#![forbid(unsafe_code)]
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

#[cfg(not(windows))]
use crate::sec_demo as imp;
#[cfg(windows)]
use crate::sec_win as imp;

pub use imp::open_action;

/// One program that starts with Windows (Run keys, Startup folders), for the MCP server.
#[derive(Clone, Debug, PartialEq)]
pub struct StartupItem {
    pub source: String,
    pub name: String,
    /// The program's path only (arguments are left out: they can hold tokens).
    pub program: crate::autoruns::SanitizedProgram,
}

/// The startup programs, read only.
pub fn startup_items() -> Vec<StartupItem> {
    imp::startup_items()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Pass,
    Warn,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Pass => "Pass",
            Status::Warn => "Warn",
            Status::Fail => "Fail",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sev {
    Info,
    Warn,
    Bad,
}

#[derive(Clone, Debug)]
pub struct Detail {
    pub text: String,
    pub sev: Sev,
    /// A running process this line refers to (enables a "Show" button).
    pub pid: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub label: &'static str,
    pub uri: &'static str,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub title: &'static str,
    pub weight: f32,
    pub status: Status,
    pub summary: String,
    pub details: Vec<Detail>,
    pub action: Option<Action>,
}

impl Check {
    pub fn new(status: Status, summary: impl Into<String>) -> Self {
        Self { title: "", weight: 1.0, status, summary: summary.into(), details: Vec::new(), action: None }
    }
    pub fn detail(mut self, sev: Sev, text: impl Into<String>) -> Self {
        self.details.push(Detail { text: text.into(), sev, pid: None });
        self
    }
    pub fn action(mut self, label: &'static str, uri: &'static str) -> Self {
        self.action = Some(Action { label, uri });
        self
    }
}

pub struct Scan {
    pub results: Vec<Option<Check>>,
    pub admin: bool,
    pub started: Instant,
    pub finished_at: Option<String>,
    rx: Receiver<(usize, Check)>,
}

impl Scan {
    /// Empty scan used until the first frame: no workers, no score, not "running".
    pub fn placeholder() -> Self {
        let (_tx, rx) = channel();
        Self { results: Vec::new(), admin: false, started: Instant::now(), finished_at: None, rx }
    }

    pub fn start(egui_ctx: eframe::egui::Context) -> Self {
        let admin = imp::is_admin();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let ctx = Arc::new(imp::build_ctx(admin));
            // A small worker pool: at most four checks (some start PowerShell) run at once.
            let next = Arc::new(AtomicUsize::new(0));
            for _ in 0..4 {
                let (ctx, tx, egui_ctx, next) = (ctx.clone(), tx.clone(), egui_ctx.clone(), next.clone());
                std::thread::spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some((title, weight, f)) = imp::CHECKS.get(i) else { break };
                    let mut c = std::panic::catch_unwind(AssertUnwindSafe(|| f(&ctx)))
                        .unwrap_or_else(|_| Check::new(Status::Warn, "This check failed unexpectedly."));
                    c.title = title;
                    c.weight = *weight;
                    if tx.send((i, c)).is_err() {
                        break;
                    }
                    egui_ctx.request_repaint();
                });
            }
        });
        Self { results: vec![None; imp::CHECKS.len()], admin, started: Instant::now(), finished_at: None, rx }
    }

    pub fn titles() -> impl Iterator<Item = &'static str> {
        imp::CHECKS.iter().map(|c| c.0)
    }

    /// Collect finished checks. Returns true if anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((i, c)) = self.rx.try_recv() {
            self.results[i] = Some(c);
            changed = true;
        }
        if changed && self.finished_at.is_none() && !self.running() {
            self.finished_at = Some(crate::procs::local_time_label());
        }
        changed
    }

    pub fn running(&self) -> bool {
        self.results.iter().any(Option::is_none)
    }

    pub fn done(&self) -> usize {
        self.results.iter().flatten().count()
    }

    /// 0-100, from the checks that have finished. `None` until at least one has.
    pub fn score(&self) -> Option<u32> {
        let (mut got, mut max) = (0.0_f32, 0.0_f32);
        for c in self.results.iter().flatten() {
            max += c.weight;
            got += c.weight
                * match c.status {
                    Status::Pass => 1.0,
                    Status::Warn => 0.5,
                    Status::Fail => 0.0,
                };
        }
        (max > 0.0).then(|| (got / max * 100.0).round() as u32)
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let mut n = (0, 0, 0);
        for c in self.results.iter().flatten() {
            match c.status {
                Status::Pass => n.0 += 1,
                Status::Warn => n.1 += 1,
                Status::Fail => n.2 += 1,
            }
        }
        n
    }
}

/// Runs every check on the calling thread pool and waits (for agent tools). Returns the checks,
/// whether the app is elevated, and the score.
pub fn run_blocking() -> (Vec<Check>, bool, Option<u32>) {
    let admin = imp::is_admin();
    let ctx = Arc::new(imp::build_ctx(admin));
    let next = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = channel();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let (ctx, tx, next) = (ctx.clone(), tx.clone(), next.clone());
        handles.push(std::thread::spawn(move || loop {
            let i = next.fetch_add(1, Ordering::SeqCst);
            let Some((title, weight, f)) = imp::CHECKS.get(i) else { break };
            let mut c = std::panic::catch_unwind(AssertUnwindSafe(|| f(&ctx)))
                .unwrap_or_else(|_| Check::new(Status::Warn, "This check failed unexpectedly."));
            c.title = title;
            c.weight = *weight;
            if tx.send((i, c)).is_err() {
                break;
            }
        }));
    }
    drop(tx);
    let mut results: Vec<Option<Check>> = vec![None; imp::CHECKS.len()];
    for (i, c) in rx {
        results[i] = Some(c);
    }
    for h in handles {
        let _ = h.join();
    }
    let checks: Vec<Check> = results.into_iter().flatten().collect();
    let (mut got, mut max) = (0.0_f32, 0.0_f32);
    for c in &checks {
        max += c.weight;
        got += c.weight
            * match c.status {
                Status::Pass => 1.0,
                Status::Warn => 0.5,
                Status::Fail => 0.0,
            };
    }
    let score = (max > 0.0).then(|| (got / max * 100.0).round() as u32);
    (checks, admin, score)
}

pub fn grade(score: u32) -> &'static str {
    match score {
        85.. => "Good",
        65..=84 => "Fair",
        _ => "At risk",
    }
}
