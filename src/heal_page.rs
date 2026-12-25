//! The Self-healing page (v0.9.4): one status card, what needs your OK, a timeline of what was
//! checked and fixed, what is watched (with Off / Ask me / Fix automatically per check) and the
//! few limits you can change. The decisions are in `heal.rs`; the system calls are in
//! `heal_ops.rs`; this file shows state and turns clicks into work on worker threads.

#![forbid(unsafe_code)]
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};

use crate::heal::{
    self, Check, CheckStatus, Engine, Event, EventKind, Fix, FixError, Headline, HealSettings, Item, ItemState, Mode, Plan, Sev,
};
use crate::heal_ops::{self, CollectInput};
use crate::icons as icon;
use crate::theme::{self, caption, card, h2, ink, muted, notice, page_header, semi, AMBER, GREEN, MUTED, RED, TEXT};
use crate::{App, Tab};

type FixResult = Result<String, FixError>;

pub struct HealUi {
    pub engine: Engine,
    log: std::path::PathBuf,
    round: Option<Receiver<(heal::Observation, Vec<String>)>>,
    fixes: Vec<(String, Receiver<FixResult>)>,
    next_at: Instant,
    last_round: Option<Instant>,
    show_all: bool,
    msg: Option<(bool, String)>,
    crash: Option<heal::CrashObs>,
    safe: bool,
    demo: bool,
    tune_open: bool,
    settings_dirty: bool,
}

impl HealUi {
    pub fn new() -> Self {
        let demo = crate::llm::demo_mode();
        let log = heal::log_path();
        let safe = crate::startup::safe_mode();
        let (settings, gate, events) = if demo {
            (HealSettings::default(), heal::Gate::default(), demo_events(crate::cmd::now_unix()))
        } else {
            (HealSettings::load(), heal::Gate::load(), heal::read_log(&log, heal::EVENTS_KEPT))
        };
        let mut engine = Engine::new(settings, gate, events);
        if demo {
            demo_items(&mut engine, crate::cmd::now_unix());
        }
        Self {
            engine,
            log,
            round: None,
            fixes: Vec::new(),
            next_at: Instant::now() + Duration::from_secs(25),
            last_round: None,
            show_all: false,
            msg: None,
            crash: crate::startup::previous_crash(),
            safe,
            demo,
            tune_open: false,
            settings_dirty: false,
        }
    }

    /// Sidebar badge: how many things wait for you.
    pub fn badge(&self) -> Option<(String, Color32)> {
        let n = self.engine.items.iter().filter(|i| matches!(i.plan, Plan::Ask(_) | Plan::NeedsAdmin(_))).count();
        if n > 0 {
            Some((n.to_string(), AMBER()))
        } else if self.safe {
            Some(("!".to_owned(), AMBER()))
        } else {
            None
        }
    }

    fn log_events(&self, ev: &[Event]) {
        heal::append_log(&self.log, ev);
    }

    fn save_settings(&mut self) {
        match self.engine.settings.clone().clamped().save() {
            Ok(()) => self.settings_dirty = false,
            Err(e) => self.msg = Some((false, e)),
        }
    }

    fn spawn_fix(&mut self, ctx: &egui::Context, order: heal::Order, know: Option<crate::knowledge::Knowledge>) {
        let (tx, rx) = channel();
        let demo = self.demo;
        let c = ctx.clone();
        std::thread::spawn(move || {
            let r = if demo {
                std::thread::sleep(Duration::from_millis(900));
                Ok("fixed (preview: nothing was changed)".to_owned())
            } else {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    heal_ops::run_fix(&order.fix, know.as_ref(), crate::cmd::now_unix())
                }))
                .unwrap_or_else(|_| Err(FixError::Failed("the fix stopped unexpectedly".to_owned())))
            };
            let _ = tx.send(r);
            c.request_repaint();
        });
        self.fixes.push((order.key, rx));
    }
}

impl App {
    /// Runs every frame: starts a round of checks on its timer, takes finished rounds and fixes.
    pub(crate) fn heal_tick(&mut self, ctx: &egui::Context) {
        // finished fixes
        let mut done = Vec::new();
        self.heal.fixes.retain(|(key, rx)| match rx.try_recv() {
            Ok(r) => {
                done.push((key.clone(), r));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => {
                done.push((key.clone(), Err(FixError::Failed("the fix stopped unexpectedly".to_owned()))));
                false
            }
        });
        for (key, r) in done {
            let now = crate::cmd::now_unix();
            let e = self.heal.engine.finished(&key, now, r);
            self.heal.log_events(&[e]);
            self.heal.engine.gate.save();
            self.heal.next_at = self.heal.next_at.min(Instant::now() + Duration::from_secs(20));
        }
        // a finished round
        if let Some(rx) = &self.heal.round {
            if let Ok((obs, notes)) = rx.try_recv() {
                self.heal.round = None;
                let now = crate::cmd::now_unix();
                let (orders, mut ev) = self.heal.engine.step(&obs, now);
                for n in notes {
                    ev.push(Event { at: now, kind: EventKind::Note, check: Check::Config, text: n });
                }
                self.heal.log_events(&ev);
                self.heal.engine.gate.save();
                let know = Some(self.know.know.clone());
                for o in orders {
                    self.heal.spawn_fix(ctx, o, know.clone());
                }
            }
        }
        if self.heal.demo || !self.heal.engine.settings.enabled {
            return;
        }
        let now = Instant::now();
        let every = Duration::from_secs(u64::from(self.heal.engine.settings.interval_min) * 60);
        // keep the GPU reader awake shortly before a round
        if self.heal.engine.settings.mode(Check::GpuTemp) != Mode::Off
            && self.heal.next_at.saturating_duration_since(now) < Duration::from_secs(20)
        {
            self.gpu.want(Duration::from_secs(30));
        }
        if now >= self.heal.next_at && self.heal.round.is_none() && !self.sampler.rows.is_empty() {
            self.heal.next_at = now + every;
            self.heal.last_round = Some(now);
            self.start_heal_round(ctx);
        }
        ctx.request_repaint_after(
            self.heal.next_at.saturating_duration_since(now).max(Duration::from_secs(1)).min(Duration::from_secs(60)),
        );
    }

    fn start_heal_round(&mut self, ctx: &egui::Context) {
        let progress = self.know.know.progress();
        let input = CollectInput {
            settings: self.heal.engine.settings.clone(),
            procs: self.sampler.rows.clone(),
            disks: self.sampler.disk_rows.clone(),
            have_stats: !self.sampler.rows.is_empty(),
            gpu_temp: self.gpu.snapshot().max_temp(),
            gpu_limit: crate::heal::GPU_TEMP_LIMIT_C,
            battery: self.battery_obs(),
            crash: self.heal.crash.clone(),
            safe_mode: self.heal.safe,
            know: Some(self.know.know.clone()),
            indexer_idle: matches!(progress.state, crate::knowledge::RunState::Idle | crate::knowledge::RunState::Done),
        };
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let now = crate::cmd::now_unix();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| heal_ops::collect(&input, now))).unwrap_or_else(|_| {
                (
                    heal::Observation { notes: vec![(Check::Config, "the check stopped unexpectedly".to_owned())], ..Default::default() },
                    Vec::new(),
                )
            });
            let _ = tx.send(r);
            c.request_repaint();
        });
        self.heal.round = Some(rx);
    }

    pub(crate) fn heal_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        let now = crate::cmd::now_unix();
        let mut check_now = false;
        let busy = self.heal.round.is_some();
        page_header(ui, icon::HEARTBEAT, "Self-healing", "Looks after this PC every few minutes and fixes small problems safely", |ui| {
            if ui.add_enabled(!busy && !self.heal.demo, egui::Button::new(format!("{}  Check now", icon::ARROWS_CLOCKWISE))).clicked() {
                check_now = true;
            }
        });
        if check_now {
            self.heal.next_at = Instant::now();
            self.heal.engine.settings.enabled = true;
        }

        if self.heal.safe {
            notice(ui, AMBER(), |ui| {
                ui.label(semi(format!("{}  Safe mode", icon::WARNING)).color(AMBER()));
                ui.label(ink("Procwell crashed twice within 5 minutes, so it restarted with the basic renderer. Know my PC re-scans, scheduled agents and automatic fixes are switched off until you close the app and open it again normally."));
                crate::feedback::report_button(
                    ui,
                    "Procwell crashed twice and restarted in safe mode",
                    "Crashed twice within 5 minutes; restarted in safe mode (basic renderer). Details are in crash.log in the app's settings folder.",
                );
            });
        }

        self.heal_status_card(ui, now);
        self.heal_items(ui, ctx, now);
        self.heal_timeline(ui, now);
        self.heal_checks(ui);
        self.heal_tuning(ui);

        if let Some((ok, m)) = self.heal.msg.clone() {
            notice(ui, if ok { GREEN() } else { RED() }, |ui| {
                ui.label(ink(m));
            });
        }
        ui.label(caption("Self-healing runs as you, with no administrator rights, and can only do the things listed here. It only works while Procwell is open. Everything it does is written to self-healing.log."));
    }

    fn heal_status_card(&mut self, ui: &mut Ui, now: i64) {
        let head = self.heal.engine.headline(now);
        let (ic, color, title, sub) = match &head {
            Headline::AllGood => (icon::CHECK_CIRCLE, GREEN(), "All good".to_owned(), "Nothing needs fixing right now.".to_owned()),
            Headline::FixedToday(n) => (
                icon::CHECK_CIRCLE,
                GREEN(),
                format!("Fixed {n} {} today", if *n == 1 { "thing" } else { "things" }),
                "Everything is fine again. The timeline below says what was done.".to_owned(),
            ),
            Headline::HeadsUp(n) => (
                icon::WARNING,
                AMBER(),
                format!("{n} heads-up{}", if *n == 1 { "" } else { "s" }),
                "Something needs a look, but there is nothing safe to fix by itself.".to_owned(),
            ),
            Headline::NeedsOk(n) => (
                icon::WARNING,
                AMBER(),
                format!("Needs your OK: {n}"),
                "These fixes wait for you. Nothing changes until you press the button.".to_owned(),
            ),
        };
        let enabled = self.heal.engine.settings.enabled;
        let all_clear = enabled && matches!(head, Headline::AllGood | Headline::FixedToday(_));
        card(ui, |ui| {
            ui.horizontal(|ui| {
                if !(all_clear && crate::graphics::spot(ui, "all-clear", 88.0)) {
                    theme::icon_badge(ui, if enabled { ic } else { icon::PLAY_CIRCLE }, if enabled { color } else { MUTED() }, 56.0);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new(if enabled { title } else { "Self-healing is paused".to_owned() })
                            .size(24.0)
                            .family(theme::semibold_family())
                            .color(TEXT()),
                    );
                    ui.label(muted(if enabled { sub } else { "Nothing is checked or fixed until you turn it on.".to_owned() }));
                    let when = match self.heal.engine.last_run {
                        Some(t) => format!("Last check {}", &crate::cmd::local_stamp(t)[11..16]),
                        None if self.heal.round.is_some() => "Checking…".to_owned(),
                        None => "First check in a moment".to_owned(),
                    };
                    let next = if enabled && !self.heal.demo {
                        let s = self.heal.next_at.saturating_duration_since(Instant::now()).as_secs();
                        format!("  ·  next in {} min", s.div_ceil(60).max(1))
                    } else {
                        String::new()
                    };
                    ui.label(caption(format!("{when}{next}  ·  checks every {} min", self.heal.engine.settings.interval_min)));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut on = self.heal.engine.settings.enabled;
                    if ui.checkbox(&mut on, ink("Self-healing on")).changed() {
                        self.heal.engine.settings.enabled = on;
                        self.save_heal_settings();
                    }
                });
            });
        });
    }

    fn save_heal_settings(&mut self) {
        self.heal.save_settings();
    }

    fn heal_items(&mut self, ui: &mut Ui, ctx: &egui::Context, now: i64) {
        let items: Vec<Item> = self.heal.engine.items.clone();
        if items.is_empty() {
            return;
        }
        ui.label(h2("Needs a look"));
        let mut approve: Option<String> = None;
        let mut dismiss: Option<String> = None;
        let mut explain = false;
        let mut open_services = false;
        for it in &items {
            let (color, ic) = match it.finding.sev {
                Sev::Bad => (RED(), icon::WARNING),
                Sev::Warn => (AMBER(), icon::WARNING),
            };
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::icon_badge(ui, ic, color, 40.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(semi(&it.finding.short));
                            ui.label(caption(it.finding.check.title()));
                        });
                        ui.add(egui::Label::new(muted(&it.finding.detail)).wrap());
                        if matches!(it.finding.check, Check::Crash) {
                            crate::feedback::report_button(ui, &it.finding.short, &format!("{}: {}", it.finding.short, it.finding.detail));
                        }
                        match (&it.plan, &it.state) {
                            (_, ItemState::Running) => {
                                ui.horizontal(|ui| {
                                    crate::theme::spinner(ui);
                                    ui.label(ink("Fixing…"));
                                });
                            }
                            (Plan::Ask(why), _) => {
                                if let Some(f) = &it.finding.fix {
                                    ui.label(caption(format!("Waiting for you: {why}.")));
                                    ui.horizontal(|ui| {
                                        if theme::primary_button(ui, true, format!("{}  Yes, {}", icon::WRENCH, short_verb(f))).clicked() {
                                            approve = Some(it.finding.key.clone());
                                        }
                                        if ui.button("Leave it alone").clicked() {
                                            dismiss = Some(it.finding.key.clone());
                                        }
                                        if ui
                                            .button(format!("{}  Explain", icon::SPARKLE))
                                            .on_hover_text("Ask the AI chat to explain this in plain English")
                                            .clicked()
                                        {
                                            explain = true;
                                        }
                                    });
                                }
                            }
                            (Plan::NeedsAdmin(help), _) => {
                                notice(ui, AMBER(), |ui| {
                                    ui.label(semi("This one needs your OK as administrator"));
                                    ui.add(egui::Label::new(ink(help)).wrap());
                                });
                                ui.horizontal(|ui| {
                                    if matches!(it.finding.fix, Some(Fix::StartService(_)))
                                        && ui.button(format!("{}  Open Services", icon::GEAR_SIX)).clicked()
                                    {
                                        open_services = true;
                                    }
                                    if ui.button("Leave it alone").clicked() {
                                        dismiss = Some(it.finding.key.clone());
                                    }
                                });
                            }
                            (Plan::Auto, _) => {
                                let t = it.waiting.clone().unwrap_or_else(|| "Fixing automatically…".to_owned());
                                ui.label(caption(format!("Set to fix automatically. {t}")));
                            }
                            (Plan::Report, _) => {
                                ui.horizontal(|ui| {
                                    if ui.button("Got it").clicked() {
                                        dismiss = Some(it.finding.key.clone());
                                    }
                                    if ui
                                        .button(format!("{}  Explain", icon::SPARKLE))
                                        .on_hover_text("Ask the AI chat to explain this in plain English")
                                        .clicked()
                                    {
                                        explain = true;
                                    }
                                });
                            }
                        }
                    });
                });
            });
        }
        if let Some(k) = approve {
            if let Some((o, ev)) = self.heal.engine.approve(&k, now) {
                self.heal.log_events(&[ev]);
                self.heal.engine.gate.save();
                let know = Some(self.know.know.clone());
                self.heal.spawn_fix(ctx, o, know);
            }
        }
        if let Some(k) = dismiss {
            let ev = self.heal.engine.dismiss(&k, now);
            self.heal.log_events(&ev);
            self.heal.save_settings();
        }
        if open_services {
            self.tab = Tab::Services;
        }
        if explain {
            let f = crate::explain::heal(&self.heal.engine, now);
            self.explain(f);
        }
    }

    fn heal_timeline(&mut self, ui: &mut Ui, now: i64) {
        ui.horizontal(|ui| {
            ui.label(h2("What happened"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(format!("{}  Explain", icon::SPARKLE))
                    .on_hover_text("Ask the AI chat to explain this timeline in plain English")
                    .clicked()
                {
                    let f = crate::explain::heal(&self.heal.engine, now);
                    self.explain(f);
                }
                ui.checkbox(&mut self.heal.show_all, ink("Show every check"));
            });
        });
        let rows: Vec<&Event> = self
            .heal
            .engine
            .events
            .iter()
            .rev()
            .filter(|e| self.heal.show_all || e.kind.headline())
            .take(if self.heal.show_all { 60 } else { 14 })
            .collect();
        card(ui, |ui| {
            if rows.is_empty() {
                crate::graphics::state_block(ui, "empty-results", "Nothing yet", "Checks and fixes appear here, newest first.");
            }
            let mut last_day = i64::MIN;
            for e in rows {
                let day = (e.at + crate::cmd::local_offset_secs()).div_euclid(86_400);
                if day != last_day {
                    last_day = day;
                    let today = (now + crate::cmd::local_offset_secs()).div_euclid(86_400);
                    let label = match today - day {
                        0 => "Today".to_owned(),
                        1 => "Yesterday".to_owned(),
                        _ => crate::cmd::local_stamp(e.at)[..10].to_owned(),
                    };
                    ui.label(caption(label));
                }
                let (c, ic) = match e.kind {
                    EventKind::Fixed => (GREEN(), icon::CHECK_CIRCLE),
                    EventKind::Resolved => (GREEN(), icon::CHECK_CIRCLE),
                    EventKind::FixFailed => (RED(), icon::X_CIRCLE),
                    EventKind::Problem => (AMBER(), icon::WARNING),
                    EventKind::Ask => (AMBER(), icon::WRENCH),
                    EventKind::Note => (MUTED(), icon::INFO),
                    EventKind::Check => (MUTED(), icon::CLOCK),
                };
                ui.horizontal(|ui| {
                    ui.label(theme::num(&crate::cmd::local_stamp(e.at)[11..16]).color(MUTED()));
                    ui.label(RichText::new(ic).color(c));
                    ui.add(egui::Label::new(ink(&e.text)).wrap());
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(caption(format!("Log file: {}", self.heal.log.display())));
                if ui.small_button(format!("{}  Copy path", icon::COPY)).clicked() {
                    ui.ctx().copy_text(self.heal.log.display().to_string());
                }
            });
        });
    }

    fn heal_checks(&mut self, ui: &mut Ui) {
        ui.label(h2("What it watches"));
        let mut changed = false;
        card(ui, |ui| {
            for (n, c) in Check::ALL.into_iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                let st = self.heal.engine.status.get(&c).cloned().unwrap_or(CheckStatus::NotYet);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 330.0).max(260.0));
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semi(c.title()));
                        ui.add(egui::Label::new(caption(check_blurb(c))).wrap());
                        let (txt, col) = match &st {
                            CheckStatus::Off => ("Off".to_owned(), MUTED()),
                            CheckStatus::NotYet => ("Not checked yet".to_owned(), MUTED()),
                            CheckStatus::Ok(t) => (format!("OK: {t}"), GREEN()),
                            CheckStatus::Problem(t) => (format!("Needs a look: {t}"), AMBER()),
                            CheckStatus::NotApplicable(t) => (t.clone(), MUTED()),
                        };
                        ui.label(RichText::new(txt).size(12.5).color(col));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut m = self.heal.engine.settings.mode(c);
                        let before = m;
                        if c.has_fix() {
                            for opt in [Mode::Auto, Mode::Ask, Mode::Off] {
                                ui.selectable_value(&mut m, opt, opt.label());
                            }
                        } else {
                            for opt in [Mode::Ask, Mode::Off] {
                                ui.selectable_value(&mut m, opt, if opt == Mode::Ask { "Tell me" } else { "Off" });
                            }
                        }
                        if m != before {
                            self.heal.engine.settings.set_mode(c, m);
                            changed = true;
                        }
                    });
                });
            }
        });
        if changed {
            self.heal.save_settings();
        }
    }

    fn heal_tuning(&mut self, ui: &mut Ui) {
        let open = self.heal.tune_open;
        if ui.button(format!("{}  {}", if open { icon::CARET_DOWN } else { icon::ARROW_RIGHT }, "Fine-tune limits")).clicked() {
            self.heal.tune_open = !open;
        }
        if !self.heal.tune_open {
            return;
        }
        let mut changed = false;
        card(ui, |ui| {
            let s = &mut self.heal.engine.settings;
            egui::Grid::new("heal_tune").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label(ink("Check every"));
                changed |= ui.add(egui::Slider::new(&mut s.interval_min, 1..=60).suffix(" min")).changed();
                ui.end_row();
                ui.label(ink("A program is a hog above"));
                changed |= ui.add(egui::Slider::new(&mut s.hog_cpu_pct, 30..=100).suffix(" % of the CPU")).changed();
                ui.end_row();
                ui.label(ink("… or above"));
                changed |= ui.add(egui::Slider::new(&mut s.hog_mem_gb, 1..=64).suffix(" GB of memory")).changed();
                ui.end_row();
                ui.label(ink("… for longer than"));
                changed |= ui.add(egui::Slider::new(&mut s.hog_minutes, 2..=120).suffix(" min")).changed();
                ui.end_row();
                ui.label(ink("Low disk space below"));
                changed |= ui.add(egui::Slider::new(&mut s.disk_min_gb, 1..=200).suffix(" GB free")).changed();
                ui.end_row();
                ui.label(ink("… or below"));
                changed |= ui.add(egui::Slider::new(&mut s.disk_min_pct, 1..=50).suffix(" % free")).changed();
                ui.end_row();
                ui.label(ink("Crash watchdog"));
                changed |= ui
                    .checkbox(&mut s.watchdog, ink("Start the app again after a crash (safe mode after two crashes in 5 minutes)"))
                    .changed();
                ui.end_row();
            });
            if !s.ignore_services.is_empty() {
                ui.separator();
                ui.label(semi("Services you told it to leave alone"));
                let mut remove: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    for n in &s.ignore_services {
                        if ui.small_button(format!("{n}  ×")).on_hover_text("Watch this service again").clicked() {
                            remove = Some(n.clone());
                        }
                    }
                });
                if let Some(n) = remove {
                    s.ignore_services.retain(|x| x != &n);
                    changed = true;
                }
            }
            ui.separator();
            if ui.button("Back to the defaults").clicked() {
                let keep = std::mem::take(&mut s.ignore_services);
                *s = HealSettings { ignore_services: keep, ..HealSettings::default() };
                changed = true;
            }
        });
        if changed {
            self.heal.engine.settings = self.heal.engine.settings.clone().clamped();
            self.heal.save_settings();
        }
    }
}

fn short_verb(f: &Fix) -> String {
    match f {
        Fix::StartService(_) => "start it".to_owned(),
        Fix::StartOllama => "start Ollama".to_owned(),
        Fix::LowerPriority { .. } => "lower its priority".to_owned(),
        Fix::CleanTemp => "clear old files".to_owned(),
        Fix::RestoreSettings(_) => "restore the backup".to_owned(),
        Fix::RestoreIndex => "restore the index".to_owned(),
    }
}

fn check_blurb(c: Check) -> &'static str {
    match c {
        Check::Services => "An automatic service that was running and stopped. Starting one usually needs administrator rights, so by default it asks and shows the steps. Windows' own core services are never touched.",
        Check::Ollama => "Ollama is installed but does not answer on this PC. Fix: start it again, as you, from its normal folder.",
        Check::Disk => "The system drive is nearly full. Fix: delete files in your Temp folder that nobody has touched for 7 days, plus this app's own leftovers. Deleting cannot be undone, so it asks first.",
        Check::Hog => "One program has used most of the CPU (or a lot of memory) for many minutes. Fix: lower its priority so the PC stays responsive. It is never closed.",
        Check::GpuTemp => "The GPU is hotter than the safety limit. This only tells you; let it cool before heavy GPU work.",
        Check::Config => "A settings file cannot be read. Fix: put the last good backup back. The damaged file is kept next to it.",
        Check::Index => "The Know my PC index cannot be read. Fix: put back the last good copy (made at most once a day). The damaged one is kept.",
        Check::Battery => "The battery is below 15% and in use, its health has fallen below 70%, or the PC is using far more power than usual on battery. This only tells you; nothing is changed.",
        Check::Crash => "This app closed unexpectedly, or is in safe mode. The watchdog starts it again once, in safe mode after two crashes in 5 minutes.",
    }
}

// ---------------------------------------------------------------------------------------------
// Preview build: a believable morning, so the page can be shown without a real PC
// ---------------------------------------------------------------------------------------------

fn demo_events(now: i64) -> std::collections::VecDeque<Event> {
    let day_start = (now + crate::cmd::local_offset_secs()).div_euclid(86_400) * 86_400 - crate::cmd::local_offset_secs();
    let at = |mins_ago: i64| (now - mins_ago * 60).max(day_start + 60);
    let e = |m: i64, kind, check, t: &str| Event { at: at(m), kind, check, text: t.to_owned() };
    [
        e(300, EventKind::Note, Check::Config, "backed up know.json, providers.json, config.json"),
        e(
            210,
            EventKind::Problem,
            Check::Ollama,
            "Ollama stopped. It is installed but did not answer on 127.0.0.1:11434 (2 checks in a row)",
        ),
        e(209, EventKind::Fixed, Check::Ollama, "Ollama stopped → Ollama restarted and answering, OK"),
        e(130, EventKind::Problem, Check::Hog, "video-encoder.exe hogging the CPU. It has used 88% of the CPU for 12 minutes"),
        e(129, EventKind::Fixed, Check::Hog, "video-encoder.exe hogging the CPU → video-encoder.exe now runs at Below normal priority, OK"),
        e(95, EventKind::Resolved, Check::Hog, "video-encoder.exe hogging the CPU: fine again"),
        e(41, EventKind::Note, Check::Index, "backed up the Know my PC index"),
        e(
            12,
            EventKind::Ask,
            Check::Services,
            "Google Update Service stopped → needs your OK (stopped Windows services is set to ask first)",
        ),
    ]
    .into_iter()
    .collect()
}

fn demo_items(engine: &mut Engine, now: i64) {
    let svc = crate::manage::Service {
        name: "gupdate".to_owned(),
        display: "Google Update Service (gupdate)".to_owned(),
        state: "Stopped".to_owned(),
        start: "Auto".to_owned(),
        account: String::new(),
        path: String::new(),
        description: String::new(),
        ..crate::manage::Service::default()
    };
    let was: std::collections::HashSet<String> = ["gupdate".to_owned()].into_iter().collect();
    for f in heal::eval_services(&[svc], &was, &[]) {
        engine.items.push(Item {
            plan: Plan::Ask("stopped Windows services is set to ask first".to_owned()),
            finding: f,
            state: ItemState::Open,
            first_seen: now - 720,
            waiting: None,
        });
    }
    for c in Check::ALL {
        let st = match c {
            Check::Services => CheckStatus::Problem("1 stopped".to_owned()),
            Check::Ollama => CheckStatus::Ok("answering on 127.0.0.1:11434".to_owned()),
            Check::Disk => CheckStatus::Ok("C: 214 GB free of 476 GB".to_owned()),
            Check::Hog => CheckStatus::Ok("busiest: chrome.exe at 9% CPU".to_owned()),
            Check::GpuTemp => CheckStatus::Ok("48 °C (limit 83 °C)".to_owned()),
            Check::Config => CheckStatus::Ok("4 settings files readable".to_owned()),
            Check::Index => CheckStatus::Ok("readable".to_owned()),
            Check::Crash => CheckStatus::Ok("the last exit was clean".to_owned()),
            Check::Battery => CheckStatus::Ok("79%, plugged in, health 71%".to_owned()),
        };
        engine.status.insert(c, st);
    }
    engine.last_run = Some(now - 4 * 60);
}

/// Preview only: after "Yes, start it" in the screenshot run, everything is fine (headline "Fixed 3 things today").
#[cfg(not(windows))]
pub fn demo_all_good(h: &mut HealUi) {
    h.engine.items.clear();
    h.engine.events.push_back(Event {
        at: crate::cmd::now_unix() - 30,
        kind: EventKind::Fixed,
        check: Check::Services,
        text: "Google Update Service stopped → gupdate started, OK".to_owned(),
    });
    h.engine.status.insert(Check::Services, CheckStatus::Ok("12 automatic services watched, none stopped by surprise".to_owned()));
}
