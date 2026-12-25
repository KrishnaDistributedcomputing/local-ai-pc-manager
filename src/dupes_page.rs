//! The Duplicate apps page (v0.9.2): groups of the same program with a keep/remove
//! recommendation, a review window that lists exactly what will run, and a one-at-a-time run with
//! progress. The decisions live in `dupes.rs`; this file only draws and wires buttons.

#![forbid(unsafe_code)]
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, Ui};

use crate::dupes::*;
use crate::icons as icon;
use crate::manage::Job;
use crate::procs::fmt_bytes;
use crate::theme::{
    self, caption, card, loading, muted, notice, page_header, pill, semi, ACCENT, AMBER, FAINT, GREEN, MUTED, RED, TEAL, TEXT,
};
use crate::App;

#[cfg(not(windows))]
use crate::dupes_demo as imp;
#[cfg(windows)]
use crate::dupes_win as imp;

pub struct DupesUi {
    pub scan: Job<Scanned>,
    pub selected: HashSet<String>,
    review: Option<ReviewState>,
    run: Option<RunState>,
    /// The last restore point attempt failed, so the review offers going on without one.
    restore_failed: bool,
}

enum ReviewState {
    Preparing(Receiver<Result<Review, String>>),
    Failed(String),
    Ready { review: Review, read: bool, no_restore: bool },
}

struct ItemUi {
    name: String,
    detail: String,
    state: Option<ItemState>,
}

struct RunState {
    rx: Option<Receiver<RunEvent>>,
    items: Vec<ItemUi>,
    restore: Option<Result<String, String>>,
    finished: Option<(usize, usize, bool, Option<String>)>,
    cancel: Arc<AtomicBool>,
    stopping: bool,
}

impl DupesUi {
    pub fn new() -> Self {
        Self { scan: Job::new(), selected: HashSet::new(), review: None, run: None, restore_failed: false }
    }

    pub fn busy(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.finished.is_none())
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.scan.poll();
        if let Some(ReviewState::Preparing(rx)) = &self.review {
            match rx.try_recv() {
                Ok(Ok(review)) => self.review = Some(ReviewState::Ready { review, read: false, no_restore: false }),
                Ok(Err(e)) => self.review = Some(ReviewState::Failed(e)),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.review = Some(ReviewState::Failed("the review stopped unexpectedly".to_owned())),
            }
        }
        let mut finished_now = false;
        if let Some(run) = &mut self.run {
            if let Some(rx) = &run.rx {
                loop {
                    match rx.try_recv() {
                        Ok(RunEvent::RestorePoint(r)) => {
                            if r.is_err() {
                                self.restore_failed = true;
                            }
                            run.restore = Some(r);
                        }
                        Ok(RunEvent::Item { index, state }) => {
                            if let Some(i) = run.items.get_mut(index) {
                                i.state = Some(state);
                            }
                        }
                        Ok(RunEvent::Finished { removed, problems, restart, stopped }) => {
                            run.finished = Some((removed, problems, restart, stopped));
                            finished_now = true;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            if run.finished.is_none() {
                                run.finished = Some((0, 1, false, Some("the run ended unexpectedly".to_owned())));
                                finished_now = true;
                            }
                            break;
                        }
                    }
                }
                if run.finished.is_some() {
                    run.rx = None;
                }
            }
        }
        if finished_now {
            self.selected.clear();
            self.scan.start(ctx, imp::scan);
        }
    }

    fn start_review(&mut self, ctx: &egui::Context) {
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r =
                std::panic::catch_unwind(|| prepare(&imp::Sys, &ids)).unwrap_or_else(|_| Err("the review failed unexpectedly".to_owned()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.review = Some(ReviewState::Preparing(rx));
    }

    fn start_run(&mut self, ctx: &egui::Context, review: Review, policy: RestorePolicy) {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let items = review
            .items
            .iter()
            .map(|i| ItemUi { name: format!("{} {}", i.entry.name, i.entry.version), detail: i.command.clone(), state: None })
            .collect();
        self.run = Some(RunState { rx: Some(rx), items, restore: None, finished: None, cancel: cancel.clone(), stopping: false });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&imp::Sys, &review, policy, &cancel, &mut |e| {
                    let _ = tx2.send(e);
                    ctx2.request_repaint();
                });
            }));
            if r.is_err() {
                let _ = tx.send(RunEvent::Finished {
                    removed: 0,
                    problems: 1,
                    restart: false,
                    stopped: Some("the run failed unexpectedly".to_owned()),
                });
            }
            ctx.request_repaint();
        });
    }
}

fn conf_color(c: Confidence) -> Color32 {
    match c {
        Confidence::High => GREEN(),
        Confidence::Medium => AMBER(),
        Confidence::Low => RED(),
    }
}

fn verdict_color(v: Verdict) -> Color32 {
    match v {
        Verdict::Keep | Verdict::KeepInUse => GREEN(),
        Verdict::Remove => AMBER(),
        Verdict::Protected(_) | Verdict::NotRemovable(_) => MUTED(),
    }
}

fn size_text(kb: Option<u64>) -> String {
    kb.map_or("size unknown".to_owned(), |k| fmt_bytes(k * 1024))
}

impl App {
    pub(crate) fn dupes_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 14.0;
        self.dupes.poll(ctx);
        if self.tab == crate::Tab::Duplicates {
            self.dupes.scan.ensure(ctx, imp::scan);
        }
        let busy = self.dupes.scan.loading();
        let mut refresh = false;
        page_header(ui, icon::STACK, "Duplicate apps", "Find extra copies of the same program and remove them safely", |ui| {
            if busy {
                crate::theme::spinner(ui);
            } else if !self.dupes.busy() && ui.button(format!("{}  Scan again", icon::ARROWS_CLOCKWISE)).clicked() {
                refresh = true;
            }
        });
        if refresh {
            self.dupes.scan.start(ctx, imp::scan);
        }
        if let Some(e) = self.dupes.scan.err() {
            notice(ui, AMBER(), |ui| {
                ui.label(RichText::new(format!("{} Could not scan installed apps: {e}", icon::WARNING)).color(AMBER()));
            });
            return;
        }
        let Some(scanned) = self.dupes.scan.ok_rc() else {
            loading(ui, "Reading installed programs and Store apps…");
            return;
        };

        self.dupes_run_card(ui, ctx);

        let with_choice: Vec<&Group> = scanned.groups.iter().filter(|g| g.candidates().next().is_some()).collect();
        let others: Vec<&Group> = scanned.groups.iter().filter(|g| g.candidates().next().is_none()).collect();
        let reclaim: u64 = with_choice.iter().map(|g| g.reclaim_kb).sum();

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::icon_badge(ui, icon::STACK, ACCENT(), 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(semi(format!(
                        "{} program(s) with extra copies, {} with something safe to remove",
                        scanned.groups.len(),
                        with_choice.len()
                    )));
                    ui.label(caption(format!(
                        "Up to {} could be freed · {} installed entries looked at · {} · nothing is ticked for you",
                        fmt_bytes(reclaim * 1024),
                        scanned.entries,
                        if scanned.prefetch { "last-run dates from Prefetch" } else { "no last-run dates (Prefetch needs administrator)" }
                    )));
                });
            });
            ui.add_space(4.0);
            ui.label(muted("Procwell never deletes files itself. A removal runs the program's own uninstaller (or Windows' package manager for Store apps), one at a time, after a System Restore point, and checks afterwards that the entry is gone. Visual C++, .NET, Python, Java, drivers, SDKs and anything this app needs are kept on purpose."));
        });
        if !scanned.admin {
            notice(ui, AMBER(), |ui| {
                ui.label(RichText::new(format!("{} Procwell is not running as administrator. All-users copies cannot be removed, no restore point can be created, and Prefetch dates cannot be read. Per-user and Store copies can still be removed (after you confirm there is no restore point).", icon::SHIELD_WARNING)).color(AMBER()));
            });
        }
        for n in &scanned.notes {
            ui.label(caption(format!("{} {n}", icon::INFO)));
        }

        let mut explain: Option<crate::explain::Facts> = None;
        let mut toggled: Vec<(String, bool)> = Vec::new();
        let now = crate::cmd::now_unix();
        if scanned.groups.is_empty() {
            card(ui, |ui| {
                crate::graphics::spot(ui, "all-clear", 120.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(format!("{} No duplicate programs were found.", icon::CHECK_CIRCLE)).color(GREEN()));
                });
            });
        }
        for g in &with_choice {
            group_card(ui, g, &self.dupes.selected, self.dupes.busy(), now, &mut toggled, &mut explain);
        }
        if !others.is_empty() {
            egui::CollapsingHeader::new(
                RichText::new(format!(
                    "Kept on purpose ({} group(s): side-by-side families, system parts, nothing removable)",
                    others.len()
                ))
                .color(MUTED()),
            )
            .id_salt("dupes_others")
            .default_open(false)
            .show(ui, |ui| {
                for g in &others {
                    group_card(ui, g, &self.dupes.selected, true, now, &mut toggled, &mut explain);
                }
            });
        }
        for (id, on) in toggled {
            if on {
                if self.dupes.selected.len() < MAX_REMOVALS {
                    self.dupes.selected.insert(id);
                } else {
                    self.status = format!("At most {MAX_REMOVALS} items can be removed in one run");
                }
            } else {
                self.dupes.selected.remove(&id);
            }
        }
        // Drop ticks for rows that no longer exist after a rescan.
        let live: HashSet<&str> = scanned.groups.iter().flat_map(|g| g.candidates().map(|m| m.entry.id.as_str())).collect();
        self.dupes.selected.retain(|id| live.contains(id.as_str()));

        if let Some(f) = explain {
            self.explain(f);
        }
        self.dupes_action_bar(ui, ctx, &scanned);
        self.dupes_review_window(ctx);
    }

    fn dupes_action_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, scanned: &Scanned) {
        let n = self.dupes.selected.len();
        let kb: u64 = scanned
            .groups
            .iter()
            .flat_map(|g| g.candidates())
            .filter(|m| self.dupes.selected.contains(&m.entry.id))
            .filter_map(|m| m.entry.size_kb)
            .sum();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(semi(if n == 0 {
                    "Nothing selected".to_owned()
                } else {
                    format!("{n} selected · about {}", fmt_bytes(kb * 1024))
                }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can = n > 0 && !self.dupes.busy() && self.dupes.review.is_none();
                    if theme::primary_button(ui, can, format!("{}  Review and remove…", icon::TRASH))
                        .on_hover_text("Shows exactly what will run. Nothing starts until you confirm there.")
                        .clicked()
                    {
                        self.dupes.start_review(ctx);
                    }
                    if n > 0 && ui.button("Clear").clicked() {
                        self.dupes.selected.clear();
                    }
                });
            });
        });
    }

    fn dupes_run_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(run) = &mut self.dupes.run else { return };
        let mut dismiss = false;
        let mut stop = false;
        let mut open_log = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let running = run.finished.is_none();
                theme::icon_badge(
                    ui,
                    if running { icon::CIRCLE_NOTCH } else { icon::CHECK_CIRCLE },
                    if running { ACCENT() } else { GREEN() },
                    32.0,
                );
                ui.label(theme::h2(if running { "Removing, one at a time" } else { "Finished" }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if running {
                        if ui.add_enabled(!run.stopping, egui::Button::new("Stop after this item")).clicked() {
                            stop = true;
                        }
                    } else if ui.button("Close").clicked() {
                        dismiss = true;
                    }
                });
            });
            match &run.restore {
                Some(Ok(t)) => {
                    ui.label(RichText::new(format!("{} {t}", icon::SHIELD_CHECK)).color(GREEN()));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("{} Restore point: {e}", icon::WARNING)).color(AMBER()));
                }
                None if run.finished.is_none() => {
                    ui.label(muted("Creating a System Restore point…"));
                }
                None => {}
            }
            for it in &run.items {
                ui.horizontal(|ui| {
                    let (glyph, color, text) = match &it.state {
                        None => (icon::DOT_OUTLINE, FAINT(), "waiting".to_owned()),
                        Some(ItemState::Checking) => (icon::CIRCLE_NOTCH, ACCENT(), "checking it is still safe…".to_owned()),
                        Some(ItemState::Running) => {
                            (icon::CIRCLE_NOTCH, ACCENT(), "its uninstaller is running (follow its window if one opens)…".to_owned())
                        }
                        Some(ItemState::Done(r)) => (
                            if r.status.success() {
                                icon::CHECK_CIRCLE
                            } else if r.status == Status::Skipped {
                                icon::DOT_OUTLINE
                            } else {
                                icon::X_CIRCLE
                            },
                            if r.status.success() {
                                GREEN()
                            } else if r.status == Status::Skipped {
                                FAINT()
                            } else {
                                RED()
                            },
                            format!("{}: {}", r.status.label(), r.detail),
                        ),
                    };
                    if matches!(it.state, Some(ItemState::Checking | ItemState::Running)) {
                        crate::theme::spinner(ui);
                    } else {
                        ui.label(RichText::new(glyph).color(color));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(semi(&it.name));
                        ui.add(egui::Label::new(caption(text)).wrap());
                        ui.add(egui::Label::new(RichText::new(&it.detail).monospace().size(11.0).color(FAINT())).truncate());
                    });
                });
            }
            if let Some((removed, problems, restart, stopped)) = &run.finished {
                ui.separator();
                ui.label(semi(format!("{removed} removed, {problems} problem(s)")));
                if let Some(s) = stopped {
                    ui.label(RichText::new(s).color(if *problems > 0 { AMBER() } else { MUTED() }));
                }
                if *restart {
                    ui.label(RichText::new(format!("{} Windows asks for a restart to finish.", icon::INFO)).color(TEAL()));
                }
                ui.horizontal(|ui| {
                    ui.label(caption(format!("Audit log: {}", imp::audit_path().display())));
                    if ui.small_button("Open folder").clicked() {
                        open_log = true;
                    }
                });
            }
        });
        if stop {
            run.cancel.store(true, Ordering::SeqCst);
            run.stopping = true;
        }
        if dismiss {
            self.dupes.run = None;
        }
        if open_log {
            if let Some(dir) = imp::audit_path().parent() {
                self.status = match crate::cmd::open_report_path(dir) {
                    Ok(()) => "Opened the audit log folder".to_owned(),
                    Err(e) => e,
                };
            }
        }
        let _ = ctx;
    }

    fn dupes_review_window(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.dupes.review else { return };
        let mut close = false;
        let mut go: Option<(Review, RestorePolicy)> = None;
        let restore_failed = self.dupes.restore_failed;
        egui::Window::new(theme::h2("Review before removing"))
            .collapsible(false)
            .resizable(false)
            .max_width(680.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| match state {
                ReviewState::Preparing(_) => {
                    ui.horizontal(|ui| {
                        crate::theme::spinner(ui);
                        ui.label(muted("Re-reading the installed apps and checking each uninstall command…"));
                    });
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                }
                ReviewState::Failed(e) => {
                    ui.label(RichText::new(format!("{} Nothing was started: {e}", icon::WARNING)).color(AMBER()));
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                }
                ReviewState::Ready { review, read, no_restore } => {
                    ui.set_max_width(660.0);
                    ui.label(RichText::new(format!("{} item(s), about {}, will be removed, one at a time, in this order. Procwell deletes no files itself: each program's own uninstaller (or Windows' package manager for a Store app) does the removing.", review.items.len(), fmt_bytes(review.total_kb * 1024))).color(TEXT()));
                    ui.add_space(4.0);
                    let can_restore = review.admin;
                    if can_restore {
                        ui.label(RichText::new(format!("{} A System Restore point is created first. If that fails, nothing is removed.", icon::SHIELD_CHECK)).color(GREEN()));
                    } else {
                        ui.label(RichText::new(format!("{} Not running as administrator: no restore point can be created.", icon::WARNING)).color(AMBER()));
                    }
                    if review.needs_admin() && !review.admin {
                        ui.label(RichText::new(format!("{} Some items are installed for all users. Start Procwell as administrator to remove them; nothing will run now.", icon::X_CIRCLE)).color(RED()));
                    }
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for it in &review.items {
                            ui.separator();
                            ui.label(semi(format!("{} {}  ·  {}  ·  {}", it.entry.name, it.entry.version, it.entry.scope.label(), size_text(it.entry.size_kb))));
                            ui.label(caption(format!("Keeps: {}", it.kept)));
                            ui.add(egui::Label::new(RichText::new(&it.command).monospace().size(12.0).color(TEXT())).wrap());
                            ui.label(caption(format!("Signature: {}{}", it.signature, if it.needs_admin { "  ·  needs administrator" } else { "" })));
                            for w in &it.warnings {
                                ui.add(egui::Label::new(RichText::new(format!("{} {w}", icon::WARNING)).color(AMBER()).size(12.5)).wrap());
                            }
                        }
                    });
                    ui.separator();
                    let need_skip = !can_restore || restore_failed;
                    if need_skip {
                        ui.checkbox(no_restore, "I understand: go on without a System Restore point");
                    }
                    ui.checkbox(read, "I have read the commands above");
                    let blocked_admin = review.needs_admin() && !review.admin;
                    let ready = *read && !blocked_admin && (!need_skip || *no_restore || (can_restore && !restore_failed));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let label = if *no_restore { format!("{}  Remove {} item(s) now", icon::TRASH, review.items.len()) } else { format!("{}  Create restore point and remove {}", icon::TRASH, review.items.len()) };
                        let b = egui::Button::new(RichText::new(label).color(Color32::WHITE).family(theme::semibold_family())).fill(if ready { RED().gamma_multiply(0.75) } else { theme::TRACK() });
                        if ui.add_enabled(ready, b).clicked() {
                            go = Some((review.clone(), if *no_restore { RestorePolicy::Skip } else { RestorePolicy::Create }));
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
            });
        if let Some((review, policy)) = go {
            self.dupes.review = None;
            self.dupes.restore_failed = false;
            self.dupes.start_run(ctx, review, policy);
        } else if close {
            self.dupes.review = None;
        }
    }

    /// Screenshot setup for the Linux preview (no real removal exists there).
    #[cfg(not(windows))]
    pub(crate) fn dupes_shot_setup(&mut self, name: &str, ctx: &egui::Context) {
        self.dupes.scan.start(ctx, imp::scan);
        self.dupes.review = None;
        self.dupes.run = None;
        match name {
            "duplicate-apps" => {}
            "duplicate-apps-review" | "duplicate-apps-run" | "duplicate-apps-done" => {
                if let Ok(s) = imp::scan() {
                    for g in s.groups.iter().filter(|g| g.confidence == Some(Confidence::High)) {
                        for m in g.candidates() {
                            self.dupes.selected.insert(m.entry.id.clone());
                        }
                    }
                    if let Ok(review) = prepare(&imp::Sys, &self.dupes.selected.iter().cloned().collect::<Vec<_>>()) {
                        if name == "duplicate-apps-review" {
                            self.dupes.review = Some(ReviewState::Ready { review, read: true, no_restore: false });
                        } else {
                            let done = name == "duplicate-apps-done";
                            let n = review.items.len();
                            let items = review
                                .items
                                .iter()
                                .enumerate()
                                .map(|(i, it)| ItemUi {
                                    name: format!("{} {}", it.entry.name, it.entry.version),
                                    detail: it.command.clone(),
                                    state: Some(if done {
                                        if i + 1 < n {
                                            ItemState::Done(ItemResult {
                                                status: Status::Removed,
                                                detail: "verified: the entry is no longer listed".to_owned(),
                                            })
                                        } else {
                                            ItemState::Done(ItemResult {
                                                status: Status::Failed,
                                                detail: "the uninstaller reported error 1603".to_owned(),
                                            })
                                        }
                                    } else if i == 0 {
                                        ItemState::Done(ItemResult {
                                            status: Status::Removed,
                                            detail: "verified: the entry is no longer listed".to_owned(),
                                        })
                                    } else if i == 1 {
                                        ItemState::Running
                                    } else {
                                        return ItemUi {
                                            name: format!("{} {}", it.entry.name, it.entry.version),
                                            detail: it.command.clone(),
                                            state: None,
                                        };
                                    }),
                                })
                                .collect();
                            self.dupes.run = Some(RunState {
                                rx: None,
                                items,
                                restore: Some(Ok("Restore point 214 created".to_owned())),
                                finished: done.then(|| {
                                    (n.saturating_sub(1), 1, false, Some("Stopped: an uninstaller reported error 1603.".to_owned()))
                                }),
                                cancel: Arc::new(AtomicBool::new(false)),
                                stopping: false,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn group_card(
    ui: &mut Ui,
    g: &Group,
    selected: &HashSet<String>,
    locked: bool,
    now: i64,
    toggled: &mut Vec<(String, bool)>,
    explain: &mut Option<crate::explain::Facts>,
) {
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::h2(&g.name));
            if !g.publisher.is_empty() {
                ui.label(caption(&g.publisher));
            }
            for k in &g.kinds {
                pill(ui, None, k.label(), ACCENT());
            }
            if let Some(f) = g.family {
                pill(ui, Some(icon::LOCK_SIMPLE), f.label(), MUTED());
            }
            if let Some(c) = g.confidence {
                pill(ui, None, c.label(), conf_color(c));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(format!("{}  Explain this", icon::SPARKLE))
                    .on_hover_text("Ask the AI chat to explain this group in plain English")
                    .clicked()
                {
                    *explain = Some(crate::explain::duplicate_group(g, now));
                }
                if g.reclaim_kb > 0 {
                    ui.label(num_text(fmt_bytes(g.reclaim_kb * 1024)));
                }
            });
        });
        ui.add(egui::Label::new(RichText::new(&g.summary).color(MUTED()).size(13.0)).wrap());
        ui.add_space(2.0);
        for m in &g.members {
            ui.horizontal(|ui| {
                let can = m.verdict.removable();
                let mut on = selected.contains(&m.entry.id);
                if ui.add_enabled(can && !locked, egui::Checkbox::without_text(&mut on)).clicked() {
                    toggled.push((m.entry.id.clone(), on));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{} {}", m.entry.name, m.entry.version)).color(TEXT()));
                        ui.label(RichText::new(m.verdict.label()).color(verdict_color(m.verdict)).family(theme::semibold_family()));
                    });
                    let arch = if m.entry.arch == Arch::Unknown { String::new() } else { format!("{} · ", m.entry.arch.label()) };
                    ui.add(
                        egui::Label::new(caption(format!(
                            "{} · {}{} · {} · {}",
                            m.entry.scope.label(),
                            arch,
                            size_text(m.entry.size_kb),
                            m.usage.last_label(now),
                            if m.entry.install_location.is_empty() {
                                "location not recorded".to_owned()
                            } else {
                                m.entry.install_location.clone()
                            }
                        )))
                        .truncate(),
                    )
                    .on_hover_text(&m.entry.install_location);
                    ui.add(egui::Label::new(RichText::new(&m.why).size(12.0).color(FAINT())).wrap());
                });
            });
        }
    });
}

fn num_text(s: String) -> RichText {
    theme::num(s).color(MUTED())
}
