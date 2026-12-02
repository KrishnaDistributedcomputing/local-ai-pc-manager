//! UI for the AUTOMATE pages: Agents (list, result, editor, history, approval queue), Chat with
//! your PC, and AI providers (settings). The work itself happens in `agent_runner` on worker
//! threads; this file only shows state and turns clicks into requests.

#![forbid(unsafe_code)]
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, Sense, Ui, Vec2};

use crate::agent_runner::{self, Done, Preview, Scheduler};
use crate::agents::{
    self, next_run, ActionKind, Agent, Approval, ApprovalState, ProviderChoice, Redactor, RunRecord, RunStatus, Schedule, Severity, Store,
    Tool, WEEKDAYS,
};
use crate::icons as icon;
use crate::llm::{self, AuthStyle, Preset, ProviderKind, Settings};
use crate::manage::Job;
use crate::secrets;
use crate::theme::{
    self, caption, card, muted, notice, num, page_header, pill, primary_button, semi, ACCENT, AMBER, BORDER, FAINT, GREEN, MUTED, RED,
    TEAL, TEXT, VIOLET,
};
use crate::{App, Tab};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Result,
    Edit,
    History,
}

pub enum Confirm {
    Approve(Approval),
    RegisterTask(Agent),
    Delete(String, String),
}

pub struct AgentsState {
    pub store: Store,
    pub agents: Vec<Agent>,
    pub problems: Vec<String>,
    pub selected: Option<String>,
    pub view: View,
    pub draft: Option<Agent>,
    pub draft_new: bool,
    pub draft_error: Option<String>,
    pub preview: Option<Job<Preview>>,
    pub runs: HashMap<String, Vec<RunRecord>>,
    /// Which run the Result view shows (None = newest).
    pub shown_run: Option<String>,
    pub last_runs: HashMap<String, i64>,
    pub running: Option<String>,
    pub queued: Vec<String>,
    pub approvals: Vec<Approval>,
    pub unread: usize,
    pub scheduler: Scheduler,
    pub confirm: Option<Confirm>,
    act_tx: Sender<(u64, Result<String, String>)>,
    act_rx: Receiver<(u64, Result<String, String>)>,
    pub acting: Vec<u64>,
    pub settings: Settings,
    pub settings_draft: Settings,
    pub settings_msg: Option<(bool, String)>,
    pub tests: [Option<Job<String>>; 3],
    pub models: Job<Vec<String>>,
    pub key_input: String,
    pub token_input: String,
    pub key_saved: bool,
    pub token_saved: bool,
    pub secret_msg: Option<(bool, String)>,
    pub chat: crate::chat_page::Chat,
    pub detect: Job<llm::Detected>,
    pub detected: Option<llm::Detected>,
    detected_at: Option<Instant>,
    /// Opens the run's data sections (screenshots).
    pub expand_sent: bool,
    refreshed: Instant,
}

fn kind_index(k: ProviderKind) -> usize {
    match k {
        ProviderKind::Copilot => 0,
        ProviderKind::Ollama => 1,
        ProviderKind::OpenAi => 2,
    }
}

impl AgentsState {
    /// Looks at Copilot, Ollama and the OpenAI-compatible settings (nothing is sent to a model).
    /// Runs on first use and then at most once a minute, or when forced.
    pub fn ensure_detected(&mut self, ctx: &egui::Context, force: bool) {
        let stale = self.detected_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
        if (force || stale) && !self.detect.loading() {
            let s = self.settings.clone();
            self.detect.start(ctx, move || Ok(llm::detect(&s)));
            self.detected_at = Some(Instant::now());
        }
    }

    /// Forget what was detected (after settings changed).
    pub fn redetect(&mut self) {
        self.detected_at = None;
    }

    pub fn new(ctx: &egui::Context) -> Self {
        let store = Store::open();
        #[cfg(not(windows))]
        if llm::demo_mode() {
            crate::agent_demo::seed(&store);
        }
        let (agents, problems) = store.load_agents().unwrap_or_else(|e| (Vec::new(), vec![e]));
        let settings = llm::load_settings();
        let (act_tx, act_rx) = channel();
        let mut s = Self {
            scheduler: Scheduler::spawn(ctx.clone(), store.clone()),
            selected: agents.first().map(|a| a.id.clone()),
            agents,
            problems,
            view: View::Result,
            draft: None,
            draft_new: false,
            draft_error: None,
            preview: None,
            runs: HashMap::new(),
            shown_run: None,
            last_runs: HashMap::new(),
            running: None,
            queued: Vec::new(),
            approvals: Vec::new(),
            unread: 0,
            confirm: None,
            act_tx,
            act_rx,
            acting: Vec::new(),
            settings_draft: settings.clone(),
            settings,
            settings_msg: None,
            tests: [None, None, None],
            models: Job::new(),
            key_input: String::new(),
            token_input: String::new(),
            key_saved: secrets::exists(secrets::OPENAI_KEY),
            token_saved: secrets::exists(secrets::COPILOT_TOKEN),
            secret_msg: None,
            chat: Default::default(),
            detect: Job::new(),
            detected: None,
            detected_at: None,
            expand_sent: false,
            refreshed: Instant::now(),
            store,
        };
        s.reload_disk();
        s
    }

    /// Re-reads run history and approvals (headless runs write them while the app is open).
    pub fn reload_disk(&mut self) {
        self.last_runs = self.store.last_runs();
        self.approvals = self.store.load_approvals();
        let ids: Vec<String> = self.agents.iter().map(|a| a.id.clone()).collect();
        self.runs.clear();
        for id in ids {
            let r = self.store.load_runs(&id, 30);
            self.runs.insert(id, r);
        }
        self.refreshed = Instant::now();
    }

    pub fn pending(&self) -> usize {
        self.approvals.iter().filter(|a| a.state == ApprovalState::Pending).count()
    }

    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    fn save(&mut self) -> Result<(), String> {
        self.store.save_agents(&self.agents)?;
        self.scheduler.wake();
        Ok(())
    }

    pub fn run_now(&mut self, id: &str) {
        if !self.queued.iter().any(|q| q == id) && self.running.as_deref() != Some(id) {
            self.queued.push(id.to_owned());
        }
        self.scheduler.run_now(id);
    }

    /// Collects finished runs and actions. Returns a status line when something finished.
    pub fn poll(&mut self, viewing: bool) -> Option<String> {
        let mut status = None;
        for d in self.scheduler.poll() {
            match d {
                Done::Started(id) => {
                    self.queued.retain(|q| q != &id);
                    self.running = Some(id);
                }
                Done::Finished(rec) => {
                    self.running = None;
                    let sev = rec.result.as_ref().map(|r| r.severity);
                    status = Some(match (&rec.error, sev) {
                        (Some(e), _) => format!("{} failed: {}", rec.agent_name, crate::safety::clip_text(e, 160)),
                        (None, Some(s)) => format!("{} finished — {}", rec.agent_name, s.label()),
                        _ => format!("{} finished", rec.agent_name),
                    });
                    if !viewing {
                        self.unread += 1;
                    }
                    self.shown_run = None;
                    self.reload_disk();
                }
                Done::Failed(id, e) => {
                    self.running = None;
                    self.queued.retain(|q| q != &id);
                    status = Some(format!("Could not run {id}: {e}"));
                }
            }
        }
        while let Ok((id, r)) = self.act_rx.try_recv() {
            self.acting.retain(|a| *a != id);
            let msg = match &r {
                Ok(m) | Err(m) => m.clone(),
            };
            let _ = self.store.update_approvals(|all| {
                if let Some(a) = all.iter_mut().find(|a| a.id == id) {
                    a.state = match r {
                        Ok(m) => ApprovalState::Done(m),
                        Err(e) => ApprovalState::Failed(e),
                    };
                }
            });
            self.approvals = self.store.load_approvals();
            status = Some(msg);
        }
        if let Some(p) = &mut self.preview {
            p.poll();
        }
        for t in self.tests.iter_mut().flatten() {
            t.poll();
        }
        self.models.poll();
        self.detect.poll();
        if let Some(Ok(d)) = self.detect.data.take() {
            self.detected = Some(d);
        }
        if self.refreshed.elapsed() > Duration::from_secs(30) {
            self.reload_disk();
        }
        status
    }
}

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Info => ACCENT,
        Severity::Low => TEAL,
        Severity::Medium => AMBER,
        Severity::High | Severity::Critical => RED,
    }
}

fn ago(ts: i64) -> String {
    let d = (crate::cmd::now_unix() - ts).max(0);
    match d {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        _ => format!("{} days ago", d / 86_400),
    }
}

fn when(ts: i64) -> String {
    let (y, mo, d, h, mi) = crate::cmd::civil(ts + crate::cmd::local_offset_secs());
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

fn provider_choice_label(c: ProviderChoice, s: &Settings) -> String {
    match c {
        ProviderChoice::Default => format!("Default ({})", s.default_provider.label()),
        ProviderChoice::Copilot => ProviderKind::Copilot.label().to_owned(),
        ProviderChoice::Ollama => ProviderKind::Ollama.label().to_owned(),
        ProviderChoice::OpenAi => ProviderKind::OpenAi.label().to_owned(),
    }
}

/// A monospace block of text in a framed, scrollable box.
pub(crate) fn code_box(ui: &mut Ui, id: &str, text: &str, max_h: f32) {
    egui::Frame::new()
        .fill(theme::BG)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt(id).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(text).monospace().size(12.0).color(TEXT)).wrap());
            });
        });
}

pub(crate) fn demo_banner(ui: &mut Ui) {
    if llm::demo_mode() {
        notice(ui, VIOLET, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon::SPARKLE).color(VIOLET));
                ui.label(semi("Preview build — mock model.").color(VIOLET));
                ui.label(muted("Answers on these pages come from a built-in mock, are marked DEMO, and no model or network is contacted."));
            });
        });
        ui.add_space(4.0);
    }
}

impl App {
    pub(crate) fn poll_agents(&mut self) {
        let viewing = self.tab == Tab::Agents;
        if let Some(s) = self.agents.poll(viewing) {
            self.status = s;
        }
        if viewing {
            self.agents.unread = 0;
        }
    }

    pub(crate) fn agents_badge(&self) -> Option<(String, Color32)> {
        let p = self.agents.pending();
        if p > 0 {
            Some((p.to_string(), AMBER))
        } else if self.agents.unread > 0 {
            Some((self.agents.unread.to_string(), ACCENT))
        } else {
            None
        }
    }

    // -----------------------------------------------------------------------------------------
    // Agents page
    // -----------------------------------------------------------------------------------------

    pub(crate) fn agents_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 14.0;
        let mut new_agent = false;
        page_header(ui, icon::ROBOT, "Agents", "Scheduled checks: read-only data in, an AI model's summary and suggestions out", |ui| {
            if primary_button(ui, true, format!("{}  New agent", icon::PLUS)).clicked() {
                new_agent = true;
            }
        });
        if new_agent {
            self.start_new_agent(None);
        }
        demo_banner(ui);
        self.provider_strip(ui, ctx);
        self.trainer_mini_card(ui);
        for p in &self.agents.problems {
            notice(ui, AMBER, |ui| {
                ui.label(RichText::new(format!("agents.json: {p}")).color(AMBER));
            });
        }
        self.approvals_card(ui, ctx);
        if self.agents.agents.is_empty() && self.agents.draft.is_none() {
            self.templates_card(ui);
            return;
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let list_w = 330.0;
            ui.allocate_ui_with_layout(Vec2::new(list_w, 10.0), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(list_w);
                ui.spacing_mut().item_spacing.y = 10.0;
                self.agent_list(ui);
            });
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 14.0;
                self.agent_detail(ui, ctx);
            });
        });
        if !self.agents.agents.is_empty() {
            self.templates_card(ui);
        }
    }

    fn provider_strip(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.agents.ensure_detected(ctx, false);
        let s = self.agents.settings.clone();
        let k = s.default_provider;
        let detected = self.agents.detected.clone();
        let ready = detected.as_ref().map(|d| d.ready(k));
        let mut use_it: Option<llm::ModelOption> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::SPARKLE, VIOLET, 36.0);
                let w = (ui.available_width() - 330.0).max(200.0);
                ui.vertical(|ui| {
                    ui.set_max_width(w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(semi(format!("Default model: {} · {}", k.label(), s.model_for(k))));
                        match ready {
                            Some(true) => pill(ui, Some(icon::CHECK_CIRCLE), "Ready", GREEN),
                            Some(false) => pill(ui, Some(icon::WARNING), "Not ready", AMBER),
                            None => {
                                ui.spinner();
                            }
                        }
                    });
                    ui.label(caption(format!(
                        "Redaction {} for cloud, {} for local · actions need your approval · no shell tool",
                        if s.redact_cloud { "on" } else { "off" },
                        if s.redact_local { "on" } else { "off" }
                    )));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(format!("{}  AI providers", icon::PLUGS_CONNECTED)).clicked() {
                        self.tab = Tab::AgentSettings;
                    }
                    if ui.button(format!("{}  Chat with your PC", icon::CHAT_CIRCLE_DOTS)).clicked() {
                        self.tab = Tab::AgentChat;
                    }
                });
            });
            if let (Some(d), Some(false)) = (&detected, ready) {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(RichText::new(d.problem(k).unwrap_or_default()).color(AMBER)).wrap());
                });
                if let Some(best) = d.best(&s) {
                    ui.horizontal(|ui| {
                        if primary_button(ui, true, format!("{}  Use {} for agents", icon::CHECK_CIRCLE, best.label())).clicked() {
                            use_it = Some(best.clone());
                        }
                        ui.label(caption(format!("{} · agents run with it from now on", crate::chat_page::where_label(&s, best.kind).0)));
                    });
                }
            }
        });
        if let Some(o) = use_it {
            self.use_model(o, ctx);
        }
    }

    /// One click: make this model the default for agents (and Chat), saved right away.
    pub(crate) fn use_model(&mut self, o: llm::ModelOption, _ctx: &egui::Context) {
        let mut s = self.agents.settings.with_model(o.kind, &o.model);
        s.default_provider = o.kind;
        match s.validate().and_then(|_| llm::save_settings(&s)) {
            Ok(()) => {
                self.agents.settings_draft = s.clone();
                self.agents.settings = s;
                self.agents.settings_msg = Some((true, format!("Using {} for agents and Chat.", o.label())));
                self.status = format!("Default model: {}", o.label());
                self.agents.chat.selected = Some(o);
                self.agents.chat.chosen = true;
            }
            Err(e) => self.agents.settings_msg = Some((false, e)),
        }
    }

    fn approvals_card(&mut self, ui: &mut Ui, _ctx: &egui::Context) {
        let pending: Vec<Approval> = self.agents.approvals.iter().filter(|a| a.state == ApprovalState::Pending).cloned().collect();
        if pending.is_empty() {
            return;
        }
        let mut approve = None;
        let mut reject = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::SHIELD_WARNING, AMBER, 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(theme::h2(format!("Waiting for your approval ({})", pending.len())));
                    ui.label(caption(
                        "Agents can only propose. Nothing below happens unless you approve it; the app re-checks the target first.",
                    ));
                });
            });
            ui.add_space(4.0);
            for a in &pending {
                ui.separator();
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 230.0).max(200.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(semi(a.action.describe()));
                        if !a.action.reason.is_empty() {
                            ui.add(egui::Label::new(muted(format!("Why: {}", a.action.reason))).wrap());
                        }
                        ui.label(caption(format!("Proposed by {} · {}", a.agent_name, ago(a.created))));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let busy = self.agents.acting.contains(&a.id);
                        if ui.add_enabled(!busy, egui::Button::new("Reject")).clicked() {
                            reject = Some(a.id);
                        }
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(RichText::new(format!("{}  Approve…", icon::CHECK)).color(Color32::WHITE))
                                    .fill(GREEN.gamma_multiply(0.55)),
                            )
                            .clicked()
                        {
                            approve = Some(a.clone());
                        }
                        if busy {
                            ui.spinner();
                        }
                    });
                });
            }
        });
        if let Some(a) = approve {
            self.agents.confirm = Some(Confirm::Approve(a));
        }
        if let Some(id) = reject {
            let _ = self.agents.store.update_approvals(|all| {
                if let Some(a) = all.iter_mut().find(|a| a.id == id) {
                    a.state = ApprovalState::Rejected;
                }
            });
            self.agents.approvals = self.agents.store.load_approvals();
            self.status = "Proposal rejected; nothing was changed".to_owned();
        }
    }

    fn agent_list(&mut self, ui: &mut Ui) {
        let offset = crate::cmd::local_offset_secs();
        let mut select = None;
        let mut toggle = None;
        for a in &self.agents.agents {
            let selected = self.agents.selected.as_deref() == Some(a.id.as_str());
            let last = self.agents.runs.get(&a.id).and_then(|r| r.first());
            let resp = egui::Frame::new()
                .fill(if selected { ACCENT.gamma_multiply(0.12) } else { theme::CARD })
                .stroke(egui::Stroke::new(1.0_f32, if selected { ACCENT.gamma_multiply(0.6) } else { BORDER }))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        let color = if a.enabled { VIOLET } else { FAINT };
                        theme::icon_badge(ui, icon::ROBOT, color, 32.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(egui::Label::new(semi(&a.name).color(if a.enabled { TEXT } else { MUTED })).truncate());
                            let sched = if a.enabled { a.schedule.label() } else { format!("Paused · {}", a.schedule.label()) };
                            ui.add(egui::Label::new(caption(sched)).truncate());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let mut on = a.enabled;
                            if ui.add(egui::Checkbox::without_text(&mut on)).on_hover_text("Enabled").changed() {
                                toggle = Some((a.id.clone(), on));
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        if self.agents.running.as_deref() == Some(a.id.as_str()) {
                            ui.spinner();
                            ui.label(caption("Running…"));
                        } else if self.agents.queued.contains(&a.id) {
                            ui.label(caption("Queued…"));
                        } else if let Some(r) = last {
                            let (t, c) = match (&r.result, r.status) {
                                (_, RunStatus::Failed) => ("Failed".to_owned(), RED),
                                (Some(res), _) => (res.severity.label().to_owned(), sev_color(res.severity)),
                                _ => ("Done".to_owned(), GREEN),
                            };
                            pill(ui, None, &t, c);
                            ui.label(caption(format!("last run {}", ago(r.started))));
                        } else {
                            ui.label(caption("Never run"));
                        }
                    });
                    if a.enabled {
                        let next = if a.run_when_closed {
                            "Windows Task Scheduler runs it".to_owned()
                        } else {
                            next_run(a, self.agents.last_runs.get(&a.id).copied(), offset).map_or(
                                "Runs when you press Run now".to_owned(),
                                |t| {
                                    if t <= crate::cmd::now_unix() {
                                        "Due now".to_owned()
                                    } else {
                                        format!("Next: {}", when(t))
                                    }
                                },
                            )
                        };
                        ui.label(caption(next));
                    }
                })
                .response;
            let resp = ui.interact(resp.rect, egui::Id::unique(("agent_card", &a.id)), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                select = Some(a.id.clone());
            }
        }
        if let Some(id) = select {
            if self.agents.selected.as_deref() != Some(id.as_str()) {
                self.agents.shown_run = None;
                self.agents.draft = None;
                if self.agents.view == View::Edit {
                    self.agents.view = View::Result;
                }
            }
            self.agents.selected = Some(id);
        }
        if let Some((id, on)) = toggle {
            if let Some(a) = self.agents.agents.iter_mut().find(|a| a.id == id) {
                a.enabled = on;
            }
            if let Err(e) = self.agents.save() {
                self.status = e;
            }
        }
    }

    fn templates_card(&mut self, ui: &mut Ui) {
        let mut add = None;
        card(ui, |ui| {
            ui.label(theme::h2("Start from a template"));
            ui.label(caption("Each template only reads data. You can change its schedule, tools and instructions before saving."));
            ui.add_space(4.0);
            let taken: Vec<String> = self.agents.agents.iter().map(|a| a.id.clone()).collect();
            let all = agents::templates();
            for row in all.chunks(3) {
                ui.columns(3, |cols| {
                    for (c, t) in cols.iter_mut().zip(row) {
                        let exists = taken.contains(&t.id);
                        egui::Frame::new()
                            .fill(theme::BG)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(egui::Margin::same(12))
                            .show(c, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(112.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    ui.label(semi(&t.name));
                                    ui.add(egui::Label::new(caption(&t.description)).wrap());
                                    ui.label(caption(t.schedule.label()).color(FAINT));
                                    if ui.button(if exists { "Add another" } else { "Use template" }).clicked() {
                                        add = Some(t.clone());
                                    }
                                });
                            });
                    }
                });
            }
        });
        if let Some(t) = add {
            self.start_new_agent(Some(t));
        }
    }

    fn start_new_agent(&mut self, template: Option<Agent>) {
        let taken: Vec<String> = self.agents.agents.iter().map(|a| a.id.clone()).collect();
        let mut a = template.unwrap_or_else(|| Agent {
            name: "New agent".to_owned(),
            description: String::new(),
            schedule: Schedule::Daily { hour: 9, minute: 0 },
            steps: vec![Tool::SystemSnapshot, Tool::TopProcesses],
            ..Agent::default()
        });
        a.id = agents::new_id(&a.name, &taken);
        a.created = crate::cmd::now_unix();
        self.agents.draft = Some(a);
        self.agents.draft_new = true;
        self.agents.draft_error = None;
        self.agents.preview = None;
        self.agents.view = View::Edit;
    }

    fn agent_detail(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.agents.draft_new && self.agents.draft.is_some() {
            self.agent_editor(ui, ctx);
            return;
        }
        let Some(id) = self.agents.selected.clone() else { return };
        let Some(agent) = self.agents.agent(&id).cloned() else { return };
        let mut run = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 140.0).max(200.0);
                ui.vertical(|ui| {
                    ui.set_max_width(w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(theme::h2(&agent.name));
                    if !agent.description.is_empty() {
                        ui.add(egui::Label::new(muted(&agent.description)).wrap());
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = self.agents.running.as_deref() == Some(id.as_str()) || self.agents.queued.contains(&id);
                    if primary_button(ui, !busy, format!("{}  Run now", icon::PLAY)).clicked() {
                        run = true;
                    }
                });
            });
            ui.horizontal(|ui| {
                for (v, label, ic) in [
                    (View::Result, "Latest result", icon::SPARKLE),
                    (View::Edit, "Edit", icon::PENCIL_SIMPLE),
                    (View::History, "History", icon::CLOCK_COUNTER_CLOCKWISE),
                ] {
                    let sel = self.agents.view == v;
                    let b = egui::Button::new(RichText::new(format!("{ic}  {label}")).color(if sel { Color32::WHITE } else { MUTED }))
                        .fill(if sel { ACCENT.gamma_multiply(0.25) } else { Color32::TRANSPARENT });
                    if ui.add(b).clicked() {
                        self.agents.view = v;
                        if v == View::Edit && self.agents.draft.as_ref().is_none_or(|d| d.id != id) {
                            self.agents.draft = Some(agent.clone());
                            self.agents.draft_new = false;
                            self.agents.draft_error = None;
                            self.agents.preview = None;
                        }
                    }
                }
            });
        });
        if run {
            self.agents.run_now(&id);
            self.agents.view = View::Result;
            self.agents.shown_run = None;
            self.status = format!("Running {}…", agent.name);
        }
        match self.agents.view {
            View::Result => self.run_result(ui, &id),
            View::Edit => self.agent_editor(ui, ctx),
            View::History => self.run_history(ui, &id),
        }
    }

    fn run_result(&mut self, ui: &mut Ui, id: &str) {
        let runs = self.agents.runs.get(id).cloned().unwrap_or_default();
        let rec = match &self.agents.shown_run {
            Some(r) => runs.iter().find(|x| &x.id == r).or(runs.first()),
            None => runs.first(),
        };
        if self.agents.running.as_deref() == Some(id) {
            theme::loading(ui, "Collecting data and asking the model…");
        }
        let Some(rec) = rec.cloned() else {
            card(ui, |ui| {
                ui.label(muted("No runs yet. Press Run now, or wait for the schedule."));
            });
            return;
        };
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                match (&rec.result, rec.status) {
                    (_, RunStatus::Failed) => pill(ui, Some(icon::WARNING), "Failed", RED),
                    (Some(r), _) => pill(ui, None, &format!("Severity: {}", r.severity.label()), sev_color(r.severity)),
                    _ => {}
                }
                if rec.status == RunStatus::Partial {
                    pill(ui, Some(icon::WARNING), "Some tools failed", AMBER);
                }
                if rec.demo {
                    pill(ui, Some(icon::SPARKLE), crate::agent_demo::LABEL, VIOLET);
                }
                ui.label(caption(format!(
                    "{} · {} · {} · {:.1} s · {} · {}",
                    when(rec.started),
                    rec.trigger,
                    rec.provider,
                    rec.duration_ms as f64 / 1000.0,
                    if rec.model.is_empty() { "-" } else { &rec.model },
                    if rec.redacted { "redacted" } else { "not redacted" }
                )));
            });
            if let Some(e) = &rec.error {
                notice(ui, RED, |ui| {
                    ui.add(egui::Label::new(RichText::new(e).color(RED)).wrap());
                });
            }
            if let Some(r) = &rec.result {
                ui.add_space(2.0);
                ui.label(theme::h2("Summary"));
                ui.add(egui::Label::new(RichText::new(&r.summary).color(TEXT).size(14.0)).wrap());
                if r.unstructured {
                    ui.label(caption("The model did not answer in the requested format; its text is shown as the summary."));
                }
                if !r.recommendations.is_empty() {
                    ui.add_space(4.0);
                    ui.label(theme::h2("Recommendations"));
                    for (i, t) in r.recommendations.iter().enumerate() {
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(format!("{}.", i + 1)).color(ACCENT));
                            ui.add(egui::Label::new(RichText::new(t).color(TEXT)).wrap());
                        });
                    }
                }
                if !r.proposed_actions.is_empty() {
                    ui.add_space(4.0);
                    ui.label(theme::h2("Proposed actions"));
                    for p in &r.proposed_actions {
                        let state = self.agents.approvals.iter().find(|a| a.run_id == rec.id && &a.action == p).map(|a| a.state.clone());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(semi(p.describe()));
                            match state {
                                Some(ApprovalState::Pending) | None => pill(ui, None, "Waiting for approval", AMBER),
                                Some(ApprovalState::Done(m)) => pill(ui, Some(icon::CHECK), &crate::safety::clip_text(&m, 60), GREEN),
                                Some(ApprovalState::Rejected) => pill(ui, None, "Rejected", MUTED),
                                Some(ApprovalState::Failed(m)) => pill(ui, Some(icon::WARNING), &crate::safety::clip_text(&m, 60), RED),
                            }
                        });
                    }
                }
                if !r.rejected.is_empty() {
                    ui.add_space(2.0);
                    egui::CollapsingHeader::new(caption(format!("{} proposal(s) refused by the app", r.rejected.len())))
                        .id_salt(("rej", &rec.id))
                        .show(ui, |ui| {
                            for x in &r.rejected {
                                ui.label(caption(format!("• {x}")));
                            }
                        });
                }
            }
        });
        card(ui, |ui| {
            ui.label(theme::h2("Run details"));
            for o in &rec.tool_outputs {
                let head = format!(
                    "{}  {} · {} ms{}",
                    if o.ok { icon::CHECK_CIRCLE } else { icon::WARNING },
                    o.tool.label(),
                    o.millis,
                    if o.ok { "" } else { " · failed" }
                );
                egui::CollapsingHeader::new(RichText::new(head).color(if o.ok { TEXT } else { AMBER }))
                    .id_salt(("tool", &rec.id, o.tool.id()))
                    .show(ui, |ui| {
                        code_box(ui, &format!("t{}{}", rec.id, o.tool.id()), &o.text, 260.0);
                    });
            }
            egui::CollapsingHeader::new(format!(
                "{}  Exactly what was sent to the model ({} characters)",
                icon::PAPER_PLANE_RIGHT,
                rec.sent.chars().count()
            ))
            .id_salt(("sent", &rec.id))
            .default_open(self.agents.expand_sent)
            .show(ui, |ui| code_box(ui, &format!("s{}", rec.id), &rec.sent, 320.0));
            egui::CollapsingHeader::new(format!("{}  Raw model response", icon::SPARKLE)).id_salt(("resp", &rec.id)).show(ui, |ui| {
                code_box(ui, &format!("r{}", rec.id), if rec.response.is_empty() { "(none)" } else { &rec.response }, 260.0)
            });
        });
    }

    fn run_history(&mut self, ui: &mut Ui, id: &str) {
        let runs = self.agents.runs.get(id).cloned().unwrap_or_default();
        let mut show = None;
        let mut clear = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::h2(format!("Run history ({})", runs.len())));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!runs.is_empty(), egui::Button::new(format!("{}  Clear history", icon::TRASH))).clicked() {
                        clear = true;
                    }
                });
            });
            ui.label(caption(format!("Saved in {} · newest 30 shown", self.agents.store.dir.join("runs").join(id).display())));
            egui::Grid::new(("hist", id)).num_columns(6).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                for h in ["When", "Trigger", "Status", "Severity", "Duration", ""] {
                    theme::table_head(ui, h, false);
                }
                ui.end_row();
                for r in &runs {
                    ui.label(num(when(r.started)));
                    ui.label(muted(&r.trigger));
                    let c = match r.status {
                        RunStatus::Ok => GREEN,
                        RunStatus::Partial => AMBER,
                        RunStatus::Failed => RED,
                    };
                    ui.label(RichText::new(r.status.label()).color(c));
                    match &r.result {
                        Some(res) => ui.label(RichText::new(res.severity.label()).color(sev_color(res.severity))),
                        None => ui.label(muted("-")),
                    };
                    ui.label(num(format!("{:.1} s", r.duration_ms as f64 / 1000.0)));
                    if ui.small_button("Open").clicked() {
                        show = Some(r.id.clone());
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(r) = show {
            self.agents.shown_run = Some(r);
            self.agents.view = View::Result;
        }
        if clear {
            self.agents.store.delete_runs(id);
            self.agents.reload_disk();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SchedKind {
    Manual,
    Every,
    Hourly,
    Daily,
    Weekly,
}

impl App {
    fn agent_editor(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let settings = self.agents.settings.clone();
        let Some(mut d) = self.agents.draft.clone() else { return };
        let mut save = false;
        let mut cancel = false;
        let mut delete = false;
        let mut preview = false;
        card(ui, |ui| {
            ui.label(theme::h2(if self.agents.draft_new { "New agent" } else { "Edit agent" }));
            egui::Grid::new("agent_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
                ui.label(muted("Name"));
                ui.add(egui::TextEdit::singleline(&mut d.name).char_limit(agents::MAX_NAME).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(muted("Description"));
                ui.add(egui::TextEdit::singleline(&mut d.description).char_limit(agents::MAX_DESCRIPTION).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(muted("Enabled"));
                ui.checkbox(&mut d.enabled, "Run on its schedule");
                ui.end_row();
                ui.label(muted("Schedule"));
                schedule_editor(ui, &mut d.schedule);
                ui.end_row();
                ui.label(muted("Model"));
                egui::ComboBox::from_id_salt("agent_provider")
                    .selected_text(provider_choice_label(d.provider, &settings))
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for c in [ProviderChoice::Default, ProviderChoice::Copilot, ProviderChoice::Ollama, ProviderChoice::OpenAi] {
                            ui.selectable_value(&mut d.provider, c, provider_choice_label(c, &settings));
                        }
                    });
                ui.end_row();
                ui.label(muted("Redaction"));
                let kind = settings.resolve(d.provider);
                let default_on = settings.redact_for(kind, None);
                let label = |r: Option<bool>| match r {
                    None => format!("Provider default ({})", if default_on { "on" } else { "off" }),
                    Some(true) => "Always redact".to_owned(),
                    Some(false) => "Never redact".to_owned(),
                };
                egui::ComboBox::from_id_salt("agent_redact").selected_text(label(d.redact)).width(300.0).show_ui(ui, |ui| {
                    for r in [None, Some(true), Some(false)] {
                        ui.selectable_value(&mut d.redact, r, label(r));
                    }
                });
                ui.end_row();
            });
        });
        card(ui, |ui| {
            ui.label(theme::h2("Steps — read-only tools"));
            ui.label(caption("The app runs these itself and gives the results to the model as data. The model cannot run anything."));
            egui::Grid::new("agent_tools").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                for (i, t) in Tool::ALL.iter().enumerate() {
                    let mut on = d.steps.contains(t);
                    if ui.checkbox(&mut on, t.label()).on_hover_text(t.detail()).changed() {
                        if on {
                            d.steps.push(*t);
                            d.steps.sort();
                        } else {
                            d.steps.retain(|x| x != t);
                        }
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        });
        card(ui, |ui| {
            ui.label(theme::h2("Instructions for the model"));
            ui.add(egui::TextEdit::multiline(&mut d.prompt).char_limit(agents::MAX_PROMPT).desired_rows(4).desired_width(f32::INFINITY));
            ui.label(caption(
                "The app adds its own safety rules and answer format around this, and marks all collected data as untrusted.",
            ));
        });
        card(ui, |ui| {
            ui.label(theme::h2("Actions (off by default)"));
            ui.label(caption("If allowed, the model may propose these. Every proposal goes to the approval queue; nothing runs on its own. Protected system processes and services are always refused."));
            for k in ActionKind::ALL {
                let mut on = d.allowed_actions.contains(&k);
                if ui.checkbox(&mut on, format!("May propose: {}", k.label())).changed() {
                    if on {
                        d.allowed_actions.push(k);
                    } else {
                        d.allowed_actions.retain(|x| *x != k);
                    }
                }
            }
        });
        card(ui, |ui| {
            ui.label(theme::h2("Output"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.output.toast, "Windows notification when severity is at least");
                egui::ComboBox::from_id_salt("notify_at").selected_text(d.output.notify_at.label()).show_ui(ui, |ui| {
                    for s in Severity::ALL {
                        ui.selectable_value(&mut d.output.notify_at, s, s.label());
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(muted("Keep the newest"));
                ui.add(egui::DragValue::new(&mut d.output.keep_runs).range(1..=agents::MAX_RUNS_KEPT));
                ui.label(muted("runs"));
            });
            ui.add_space(2.0);
            ui.checkbox(&mut d.run_when_closed, "Run when the app is closed (Windows Task Scheduler)");
            ui.label(caption(
                "Creates a task for your account only, not elevated, that starts this app with --run-agent and --headless on the same schedule. You confirm it first; switching this off removes the task.",
            ));
        });
        if let Some(e) = &self.agents.draft_error {
            notice(ui, RED, |ui| {
                ui.label(RichText::new(e).color(RED));
            });
        }
        ui.horizontal(|ui| {
            if primary_button(ui, true, "Save").clicked() {
                save = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
            let loading = self.agents.preview.as_ref().is_some_and(Job::loading);
            if ui.add_enabled(!loading, egui::Button::new(format!("{}  Preview what will be sent", icon::EYE))).clicked() {
                preview = true;
            }
            if !self.agents.draft_new {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(RichText::new(format!("{}  Delete agent", icon::TRASH)).color(RED)).clicked() {
                        delete = true;
                    }
                });
            }
        });
        self.preview_card(ui);
        if preview {
            let (a, s) = (d.clone(), settings.clone());
            let mut job = Job::new();
            job.start(ctx, move || Ok(agent_runner::preview(&a, &s)));
            self.agents.preview = Some(job);
        }
        self.agents.draft = Some(d.clone());
        if cancel {
            self.agents.draft = None;
            self.agents.draft_new = false;
            self.agents.preview = None;
            self.agents.view = View::Result;
        } else if delete {
            self.agents.confirm = Some(Confirm::Delete(d.id.clone(), d.name.clone()));
        } else if save {
            self.save_draft(d);
        }
    }

    fn save_draft(&mut self, mut d: Agent) {
        d.name = d.name.trim().to_owned();
        if let Err(e) = d.validate() {
            self.agents.draft_error = Some(e);
            return;
        }
        let old = self.agents.agent(&d.id).cloned();
        let was_task = old.as_ref().is_some_and(|o| o.run_when_closed);
        if d.run_when_closed && matches!(d.schedule, Schedule::Manual) {
            self.agents.draft_error = Some("A manual agent cannot run when the app is closed; pick a schedule".to_owned());
            return;
        }
        if d.run_when_closed && (!was_task || old.as_ref().is_some_and(|o| o.schedule != d.schedule)) {
            // Saved only after the owner confirms the scheduled task.
            self.agents.confirm = Some(Confirm::RegisterTask(d));
            return;
        }
        if was_task && !d.run_when_closed {
            match agent_runner::remove_task(&d.id) {
                Ok(m) => self.status = m,
                Err(e) => {
                    self.agents.draft_error = Some(format!("Could not remove the scheduled task: {e}"));
                    return;
                }
            }
        }
        self.commit_agent(d);
    }

    fn commit_agent(&mut self, d: Agent) {
        if let Some(a) = self.agents.agents.iter_mut().find(|a| a.id == d.id) {
            *a = d.clone();
        } else {
            if self.agents.agents.len() >= agents::MAX_AGENTS {
                self.agents.draft_error = Some(format!("At most {} agents", agents::MAX_AGENTS));
                return;
            }
            self.agents.agents.push(d.clone());
        }
        match self.agents.save() {
            Ok(()) => {
                if self.status.is_empty() || !self.status.contains("task") {
                    self.status = format!("Saved {}", d.name);
                }
                self.agents.selected = Some(d.id);
                self.agents.draft = None;
                self.agents.draft_new = false;
                self.agents.draft_error = None;
                self.agents.view = View::Result;
                self.agents.reload_disk();
            }
            Err(e) => self.agents.draft_error = Some(e),
        }
    }

    fn preview_card(&mut self, ui: &mut Ui) {
        let Some(job) = &self.agents.preview else { return };
        if job.loading() {
            theme::loading(ui, "Collecting data (nothing is sent)…");
            return;
        }
        let Some(p) = job.ok() else { return };
        card(ui, |ui| {
            ui.label(theme::h2("Preview — this is exactly what a run sends"));
            ui.horizontal_wrapped(|ui| {
                pill(ui, None, &p.provider, VIOLET);
                pill(ui, None, if p.cloud { "Leaves this PC" } else { "Stays on this PC" }, if p.cloud { AMBER } else { GREEN });
                pill(
                    ui,
                    None,
                    if p.redacted { "Names, paths, e-mail, IP and MAC redacted" } else { "Not redacted" },
                    if p.redacted { GREEN } else { AMBER },
                );
                ui.label(caption(format!("{} tools · {} characters · nothing was sent", p.outputs.len(), p.prompt.chars())));
            });
            for o in p.outputs.iter().filter(|o| !o.ok) {
                ui.label(RichText::new(format!("{} {} failed: {}", icon::WARNING, o.tool.label(), o.text)).color(AMBER));
            }
            code_box(ui, "preview_text", &p.prompt.as_text(), 360.0);
            ui.label(caption("The health report tool is skipped in previews because it writes files."));
        });
    }

    pub(crate) fn agents_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.agents.confirm else { return };
        let (title, lines, button, danger): (String, Vec<(String, Color32)>, &str, bool) = match c {
            Confirm::Approve(a) => (
                "Approve this action?".to_owned(),
                vec![
                    (a.action.describe(), TEXT),
                    (format!("Proposed by the agent \"{}\". Reason given by the model: {}", a.agent_name, if a.action.reason.is_empty() { "(none)" } else { &a.action.reason }), MUTED),
                    ("The model's reason is a suggestion, not a fact. The app checks again that the target is the same process or service and is not protected before doing anything.".to_owned(), MUTED),
                ],
                "Approve and run",
                true,
            ),
            Confirm::RegisterTask(a) => (
                "Create a scheduled task?".to_owned(),
                vec![
                    (format!("Task Scheduler will run \"{}\" {} even when this app is closed.", a.name, a.schedule.label().to_lowercase()), TEXT),
                    (format!("Task name: {}", agent_runner::task_name(&a.id)), MUTED),
                    ("It runs as you, not as administrator, and only starts this app with --run-agent and --headless. Turn the option off to remove it.".to_owned(), MUTED),
                ],
                "Create task and save",
                false,
            ),
            Confirm::Delete(_, name) => (
                format!("Delete {name}?"),
                vec![("Its run history is deleted too. Its scheduled task, if any, is removed.".to_owned(), MUTED)],
                "Delete",
                true,
            ),
        };
        let mut go = false;
        let mut close = false;
        egui::Window::new(theme::h2(&title))
            .collapsible(false)
            .resizable(false)
            .max_width(520.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                for (line, color) in &lines {
                    ui.add(egui::Label::new(RichText::new(line).color(*color)).wrap());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new(button).color(Color32::WHITE).family(theme::semibold_family()))
                        .fill(if danger { RED.gamma_multiply(0.75) } else { ACCENT.gamma_multiply(0.9) });
                    if ui.add(b).clicked() {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                let _ = ui.allocate_exact_size(Vec2::new(420.0, 0.0), Sense::hover());
            });
        if close {
            self.agents.confirm = None;
            return;
        }
        if !go {
            return;
        }
        match self.agents.confirm.take() {
            Some(Confirm::Approve(a)) => {
                let allowed = if a.agent_id == agent_runner::CHAT_AGENT_ID {
                    // Proposed from Chat: each action is shown to the owner here and re-checked at run time.
                    crate::agents::ActionKind::ALL.to_vec()
                } else {
                    self.agents.agent(&a.agent_id).map(|x| x.allowed_actions.clone()).unwrap_or_default()
                };
                let tx = self.agents.act_tx.clone();
                let ctx2 = ctx.clone();
                self.agents.acting.push(a.id);
                self.status = format!("{}…", a.action.describe());
                std::thread::spawn(move || {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::agent_tools::execute(&a.action, &allowed)))
                        .unwrap_or_else(|_| Err("the action failed unexpectedly".to_owned()));
                    let _ = tx.send((a.id, r));
                    ctx2.request_repaint();
                });
            }
            Some(Confirm::RegisterTask(d)) => match agent_runner::register_task(&d) {
                Ok(m) => {
                    self.status = m;
                    self.commit_agent(d);
                }
                Err(e) => self.agents.draft_error = Some(format!("Could not create the scheduled task: {e}")),
            },
            Some(Confirm::Delete(id, name)) => {
                if self.agents.agent(&id).is_some_and(|a| a.run_when_closed) {
                    if let Err(e) = agent_runner::remove_task(&id) {
                        self.status = format!("Could not remove the scheduled task: {e}");
                        return;
                    }
                }
                self.agents.agents.retain(|a| a.id != id);
                match self.agents.save() {
                    Ok(()) => {
                        self.agents.store.delete_runs(&id);
                        let _ =
                            self.agents.store.update_approvals(|all| all.retain(|a| a.agent_id != id || a.state != ApprovalState::Pending));
                        self.agents.selected = self.agents.agents.first().map(|a| a.id.clone());
                        self.agents.draft = None;
                        self.agents.view = View::Result;
                        self.agents.reload_disk();
                        self.status = format!("Deleted {name}");
                    }
                    Err(e) => self.status = e,
                }
            }
            None => {}
        }
    }
}

fn schedule_editor(ui: &mut Ui, s: &mut Schedule) {
    let kind = match s {
        Schedule::Manual => SchedKind::Manual,
        Schedule::EveryMinutes { .. } => SchedKind::Every,
        Schedule::Hourly { .. } => SchedKind::Hourly,
        Schedule::Daily { .. } => SchedKind::Daily,
        Schedule::Weekly { .. } => SchedKind::Weekly,
    };
    let label = |k: SchedKind| match k {
        SchedKind::Manual => "Manual only",
        SchedKind::Every => "Every N minutes",
        SchedKind::Hourly => "Hourly",
        SchedKind::Daily => "Daily",
        SchedKind::Weekly => "Weekly",
    };
    ui.horizontal(|ui| {
        let mut k = kind;
        egui::ComboBox::from_id_salt("sched_kind").selected_text(label(k)).width(150.0).show_ui(ui, |ui| {
            for x in [SchedKind::Manual, SchedKind::Every, SchedKind::Hourly, SchedKind::Daily, SchedKind::Weekly] {
                ui.selectable_value(&mut k, x, label(x));
            }
        });
        if k != kind {
            *s = match k {
                SchedKind::Manual => Schedule::Manual,
                SchedKind::Every => Schedule::EveryMinutes { minutes: 60 },
                SchedKind::Hourly => Schedule::Hourly { minute: 0 },
                SchedKind::Daily => Schedule::Daily { hour: 9, minute: 0 },
                SchedKind::Weekly => Schedule::Weekly { weekday: 0, hour: 9, minute: 0 },
            };
        }
        let time = |ui: &mut Ui, hour: &mut u8, minute: &mut u8| {
            ui.label(muted("at"));
            ui.add(egui::DragValue::new(hour).range(0..=23).custom_formatter(|v, _| format!("{v:02}")));
            ui.label(":");
            ui.add(egui::DragValue::new(minute).range(0..=59).custom_formatter(|v, _| format!("{v:02}")));
        };
        match s {
            Schedule::Manual => {
                ui.label(caption("Runs only when you press Run now"));
            }
            Schedule::EveryMinutes { minutes } => {
                ui.add(egui::DragValue::new(minutes).range(agents::MIN_EVERY_MINUTES..=agents::MAX_EVERY_MINUTES));
                ui.label(muted("minutes"));
            }
            Schedule::Hourly { minute } => {
                ui.label(muted("at minute"));
                ui.add(egui::DragValue::new(minute).range(0..=59));
            }
            Schedule::Daily { hour, minute } => time(ui, hour, minute),
            Schedule::Weekly { weekday, hour, minute } => {
                egui::ComboBox::from_id_salt("sched_day").selected_text(WEEKDAYS[usize::from(*weekday).min(6)]).show_ui(ui, |ui| {
                    for (i, d) in WEEKDAYS.iter().enumerate() {
                        ui.selectable_value(weekday, i as u8, *d);
                    }
                });
                time(ui, hour, minute);
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Chat with your PC
// ---------------------------------------------------------------------------------------------

impl App {
    // -----------------------------------------------------------------------------------------
    // AI providers
    // -----------------------------------------------------------------------------------------

    pub(crate) fn agent_settings_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 14.0;
        let mut save = false;
        page_header(ui, icon::PLUGS_CONNECTED, "AI providers", "Which model agents and Chat use, and how keys are kept", |ui| {
            if primary_button(ui, true, "Save settings").clicked() {
                save = true;
            }
        });
        demo_banner(ui);
        if let Some((ok, m)) = &self.agents.settings_msg {
            notice(ui, if *ok { GREEN } else { RED }, |ui| {
                ui.label(RichText::new(m).color(if *ok { GREEN } else { RED }));
            });
        }
        self.ready_card(ui, ctx);
        let s = &mut self.agents.settings_draft;
        card(ui, |ui| {
            ui.label(theme::h2("Default provider"));
            ui.horizontal(|ui| {
                for k in ProviderKind::ALL {
                    ui.radio_value(&mut s.default_provider, k, k.label());
                }
            });
            ui.label(caption("Each agent can pick its own provider in its editor."));
        });
        self.copilot_card(ui, ctx);
        self.ollama_card(ui, ctx);
        self.openai_card(ui, ctx);
        let s = &mut self.agents.settings_draft;
        card(ui, |ui| {
            ui.label(theme::h2("Privacy"));
            ui.checkbox(&mut s.redact_cloud, "Redact before sending to cloud providers (GitHub Copilot, OpenAI, Azure, Groq)");
            ui.checkbox(&mut s.redact_local, "Redact before sending to local providers (Ollama, LM Studio on this PC)");
            ui.label(caption("Redaction replaces your Windows user name, the PC name, profile folders in paths, e-mail, IP and MAC addresses with <user>, <pc>, <email>, <ip>, <mac>. Program and process names are kept so the answer stays useful."));
            let sample = r"C:\Users\dana\AppData\Local\Temp\setup.exe on DANA-PC, dana@example.com, 192.168.1.20";
            ui.label(caption(format!("Example: {sample}")));
            ui.label(caption(format!("Sent as: {}", Redactor::new("dana", "DANA-PC").apply(sample))).color(GREEN));
            ui.horizontal(|ui| {
                ui.label(muted("Time limit per request"));
                ui.add(egui::DragValue::new(&mut s.timeout_secs).range(10..=600).suffix(" s"));
            });
        });
        let s = &self.agents.settings_draft;
        if save {
            match s.validate().and_then(|_| llm::save_settings(s)) {
                Ok(()) => {
                    self.agents.settings = s.clone();
                    self.agents.redetect();
                    self.agents.settings_msg =
                        Some((true, "Saved. API keys are not in this file; they are in Windows Credential Manager.".to_owned()));
                    self.status = "AI provider settings saved".to_owned();
                }
                Err(e) => self.agents.settings_msg = Some((false, e)),
            }
        }
    }

    /// "What is ready on this PC": green badges, and one click to use a model.
    fn ready_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.agents.ensure_detected(ctx, false);
        let s = self.agents.settings.clone();
        let detected = self.agents.detected.clone();
        let detecting = self.agents.detect.loading();
        let mut refresh = false;
        let mut use_it: Option<llm::ModelOption> = None;
        let mut copy_install = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::CHECK_CIRCLE, GREEN, 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(theme::h2("What is ready on this PC"));
                    ui.label(caption("Found automatically. Pick one with a single click; Chat and agents use it."));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if detecting {
                        ui.spinner();
                    } else if ui.button(format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                        refresh = true;
                    }
                });
            });
            let Some(d) = &detected else {
                ui.label(muted("Looking for Copilot, Ollama and other models…"));
                return;
            };
            ui.separator();
            for k in ProviderKind::ALL {
                let opts: Vec<llm::ModelOption> = d.options(&s).into_iter().filter(|o| o.kind == k).collect();
                ui.horizontal_wrapped(|ui| {
                    ui.label(semi(k.label()));
                    if d.ready(k) {
                        pill(ui, Some(icon::CHECK_CIRCLE), "Ready", GREEN);
                        let (w, cloud) = crate::chat_page::where_label(&s, k);
                        pill(ui, None, w, if cloud { AMBER } else { GREEN });
                    } else {
                        pill(ui, Some(icon::WARNING), "Not ready", AMBER);
                    }
                });
                if let Some(why) = d.problem(k) {
                    ui.add(egui::Label::new(caption(why)).wrap());
                    if k == ProviderKind::Copilot && matches!(d.copilot, llm::copilot::Status::Shim(_) | llm::copilot::Status::NotFound) {
                        ui.horizontal(|ui| {
                            ui.label(num("winget install GitHub.Copilot"));
                            if ui.small_button("Copy").clicked() {
                                copy_install = true;
                            }
                        });
                    }
                }
                for o in &opts {
                    let is_default = s.default_provider == o.kind
                        && (s.model_for(o.kind) == o.model
                            || (o.kind == ProviderKind::Ollama
                                && llm::pick_installed(&s.ollama.model, std::slice::from_ref(&o.model)).is_some()));
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(num(&o.model));
                        if is_default {
                            pill(ui, Some(icon::CHECK), "Default", ACCENT);
                        } else if ui.small_button("Use this model").clicked() {
                            use_it = Some(o.clone());
                        }
                    });
                }
                ui.add_space(2.0);
            }
        });
        if refresh {
            self.agents.ensure_detected(ctx, true);
        }
        if copy_install {
            ctx.copy_text("winget install GitHub.Copilot".to_owned());
            self.status = "Copied: winget install GitHub.Copilot".to_owned();
        }
        if let Some(o) = use_it {
            self.use_model(o, ctx);
        }
    }

    fn test_row(&mut self, ui: &mut Ui, ctx: &egui::Context, kind: ProviderKind) {
        let i = kind_index(kind);
        ui.horizontal(|ui| {
            let busy = self.agents.tests[i].as_ref().is_some_and(Job::loading);
            if ui.add_enabled(!busy, egui::Button::new(format!("{}  Test connection", icon::LIGHTNING))).clicked() {
                let s = self.agents.settings_draft.clone();
                let mut job = Job::new();
                job.start(ctx, move || {
                    s.validate()?;
                    llm::test_connection(&s, kind)
                });
                self.agents.tests[i] = Some(job);
            }
            if let Some(j) = &self.agents.tests[i] {
                if j.loading() {
                    ui.spinner();
                    ui.label(caption("Testing…"));
                } else if let Some(m) = j.ok() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {m}", icon::CHECK_CIRCLE)).color(GREEN)).wrap());
                } else if let Some(e) = j.err() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING)).color(RED)).wrap());
                }
            }
        });
    }

    fn provider_head(ui: &mut Ui, title: &str, sub: &str, color: Color32, default: bool, ic: &str) {
        ui.horizontal(|ui| {
            theme::icon_badge(ui, ic, color, 36.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(theme::h2(title));
                    if default {
                        pill(ui, None, "Default", ACCENT);
                    }
                });
                ui.add(egui::Label::new(caption(sub)).wrap());
            });
        });
    }

    fn copilot_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let default = self.agents.settings_draft.default_provider == ProviderKind::Copilot;
        let mut sign_in = false;
        let mut save_token = false;
        let mut remove_token = false;
        card(ui, |ui| {
            Self::provider_head(
                ui,
                "GitHub Copilot",
                "Uses the official GitHub Copilot CLI with your Copilot subscription. The app starts it with every Copilot tool switched off (no shell, files, web or MCP) and the prompt on standard input.",
                ACCENT,
                default,
                icon::SPARKLE,
            );
            let c = &mut self.agents.settings_draft.copilot;
            egui::Grid::new("copilot_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
                ui.label(muted("Install"));
                ui.horizontal(|ui| {
                    ui.label(num("winget install GitHub.Copilot"));
                    ui.label(caption("(or npm install -g @github/copilot)"));
                });
                ui.end_row();
                ui.label(muted("Copilot CLI"));
                ui.add(egui::TextEdit::singleline(&mut c.cli_path).hint_text("Found automatically (WinGet)").desired_width(420.0));
                ui.end_row();
                ui.label(muted("Model"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.model).desired_width(200.0));
                    ui.menu_button("Suggestions", |ui| {
                        for m in llm::COPILOT_MODELS {
                            if ui.button(m).clicked() {
                                c.model = m.to_owned();
                                ui.close();
                            }
                        }
                    });
                    ui.label(caption("auto lets Copilot choose; your plan decides which models are available"));
                });
                ui.end_row();
                ui.label(muted("Sign-in"));
                ui.horizontal(|ui| {
                    if ui.button(format!("{}  Sign in with GitHub", icon::ARROW_SQUARE_OUT)).clicked() {
                        sign_in = true;
                    }
                    ui.label(caption("Opens Copilot's own sign-in (copilot login) in a console window"));
                });
                ui.end_row();
                ui.label(muted("Or a token"));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agents.token_input)
                            .password(true)
                            .hint_text("github_pat_…")
                            .desired_width(260.0),
                    );
                    if ui
                        .add_enabled(!self.agents.token_input.trim().is_empty(), egui::Button::new(format!("{}  Save", icon::KEY)))
                        .clicked()
                    {
                        save_token = true;
                    }
                    if ui.add_enabled(self.agents.token_saved, egui::Button::new("Remove")).clicked() {
                        remove_token = true;
                    }
                });
                ui.end_row();
                ui.label("");
                ui.label(caption(if self.agents.token_saved {
                    "A token is saved in Windows Credential Manager; it is given to the CLI as COPILOT_GITHUB_TOKEN"
                } else {
                    "Fine-grained personal access token with the \"Copilot Requests\" permission. Classic ghp_ tokens do not work."
                }));
                ui.end_row();
                ui.label(muted("Safety"));
                ui.checkbox(&mut c.allow_unsigned, "Allow an unsigned copilot.exe (off: only digitally signed builds are started)");
                ui.end_row();
            });
            self.test_row(ui, ctx, ProviderKind::Copilot);
        });
        if sign_in {
            let c = self.agents.settings_draft.copilot.clone();
            self.agents.secret_msg = None;
            self.status = match llm::copilot::sign_in(&c) {
                Ok(m) | Err(m) => m,
            };
        }
        if save_token {
            let t = std::mem::take(&mut self.agents.token_input);
            self.status = match secrets::check_github_token(&t).and_then(|_| secrets::store(secrets::COPILOT_TOKEN, &t)) {
                Ok(()) => {
                    self.agents.token_saved = true;
                    "GitHub token saved in Windows Credential Manager".to_owned()
                }
                Err(e) => e,
            };
            drop(secrets::Secret::new(t));
        }
        if remove_token {
            self.status = match secrets::delete(secrets::COPILOT_TOKEN) {
                Ok(()) => {
                    self.agents.token_saved = false;
                    "GitHub token removed".to_owned()
                }
                Err(e) => e,
            };
        }
    }

    fn ollama_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let default = self.agents.settings_draft.default_provider == ProviderKind::Ollama;
        let mut refresh = false;
        card(ui, |ui| {
            Self::provider_head(
                ui,
                "Ollama (local)",
                "Runs a model on this PC; nothing leaves it. Install from ollama.com, then for example: ollama pull llama3.2",
                GREEN,
                default,
                icon::CPU,
            );
            let o = &mut self.agents.settings_draft.ollama;
            egui::Grid::new("ollama_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
                ui.label(muted("Base URL"));
                ui.add(egui::TextEdit::singleline(&mut o.base_url).desired_width(320.0));
                ui.end_row();
                ui.label(muted("Model"));
                ui.horizontal(|ui| {
                    let models = self.agents.models.ok().cloned().unwrap_or_default();
                    egui::ComboBox::from_id_salt("ollama_model").selected_text(o.model.clone()).width(220.0).show_ui(ui, |ui| {
                        if models.is_empty() {
                            ui.label(caption("Press Refresh to list installed models"));
                        }
                        for m in &models {
                            ui.selectable_value(&mut o.model, m.clone(), m);
                        }
                    });
                    if ui.button(format!("{}  Refresh", icon::ARROWS_CLOCKWISE)).clicked() {
                        refresh = true;
                    }
                    if self.agents.models.loading() {
                        ui.spinner();
                    } else if let Some(e) = self.agents.models.err() {
                        ui.label(RichText::new(crate::safety::clip_text(e, 80)).color(RED).size(12.0));
                    } else if let Some(m) = self.agents.models.ok() {
                        ui.label(caption(format!("{} installed", m.len())));
                    }
                });
                ui.end_row();
            });
            self.test_row(ui, ctx, ProviderKind::Ollama);
        });
        if refresh {
            let o = self.agents.settings_draft.ollama.clone();
            self.agents.models.start(ctx, move || llm::ollama_models(&o));
        }
    }

    fn openai_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let default = self.agents.settings_draft.default_provider == ProviderKind::OpenAi;
        let mut save_key = false;
        let mut remove_key = false;
        card(ui, |ui| {
            Self::provider_head(ui, "OpenAI-compatible", "OpenAI, Azure OpenAI, Groq, LM Studio or any server with a /chat/completions endpoint. HTTPS is required except on this PC.", TEAL, default, icon::GLOBE_SIMPLE);
            let o = &mut self.agents.settings_draft.openai;
            egui::Grid::new("openai_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
                ui.label(muted("Service"));
                let before = o.preset;
                egui::ComboBox::from_id_salt("openai_preset").selected_text(o.preset.label()).width(220.0).show_ui(ui, |ui| {
                    for p in Preset::ALL {
                        ui.selectable_value(&mut o.preset, p, p.label());
                    }
                });
                if o.preset != before && o.preset != Preset::Custom {
                    let (u, m, a) = o.preset.defaults();
                    o.base_url = u.to_owned();
                    o.model = m.to_owned();
                    o.auth = a;
                }
                ui.end_row();
                ui.label(muted("Base URL"));
                ui.add(egui::TextEdit::singleline(&mut o.base_url).desired_width(420.0));
                ui.end_row();
                ui.label(muted(if o.preset == Preset::Azure { "Deployment" } else { "Model" }));
                ui.add(egui::TextEdit::singleline(&mut o.model).desired_width(260.0));
                ui.end_row();
                ui.label(muted("Key sent as"));
                let al = |a: AuthStyle| match a {
                    AuthStyle::Bearer => "Authorization: Bearer",
                    AuthStyle::ApiKeyHeader => "api-key header (Azure keys)",
                    AuthStyle::None => "No key (local servers)",
                };
                egui::ComboBox::from_id_salt("openai_auth").selected_text(al(o.auth)).width(260.0).show_ui(ui, |ui| {
                    for a in [AuthStyle::Bearer, AuthStyle::ApiKeyHeader, AuthStyle::None] {
                        ui.selectable_value(&mut o.auth, a, al(a));
                    }
                });
                ui.end_row();
                ui.label(muted("API key"));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agents.key_input)
                            .password(true)
                            .hint_text(if self.agents.key_saved { "saved — type to replace" } else { "paste the key" })
                            .desired_width(260.0),
                    );
                    if ui.add_enabled(!self.agents.key_input.trim().is_empty(), egui::Button::new(format!("{}  Save", icon::KEY))).clicked()
                    {
                        save_key = true;
                    }
                    if ui.add_enabled(self.agents.key_saved, egui::Button::new("Remove")).clicked() {
                        remove_key = true;
                    }
                });
                ui.end_row();
                ui.label("");
                ui.label(caption(if self.agents.key_saved {
                    "Saved in Windows Credential Manager (never in a file or log)"
                } else {
                    "Kept in Windows Credential Manager, never in a file or log"
                }));
                ui.end_row();
            });
            if let Err(e) = llm::validate_base_url(&o.base_url) {
                ui.label(RichText::new(format!("{} {e}", icon::WARNING)).color(AMBER).size(12.5));
            }
            self.test_row(ui, ctx, ProviderKind::OpenAi);
        });
        if save_key {
            let k = std::mem::take(&mut self.agents.key_input);
            self.status = match secrets::store(secrets::OPENAI_KEY, &k) {
                Ok(()) => {
                    self.agents.key_saved = true;
                    "API key saved in Windows Credential Manager".to_owned()
                }
                Err(e) => e,
            };
            drop(secrets::Secret::new(k));
        }
        if remove_key {
            self.status = match secrets::delete(secrets::OPENAI_KEY) {
                Ok(()) => {
                    self.agents.key_saved = false;
                    "API key removed".to_owned()
                }
                Err(e) => e,
            };
        }
    }
}

#[cfg(not(windows))]
impl App {
    /// Screenshot driver: puts the Agents pages into the state each picture shows.
    pub(crate) fn agents_shot_setup(&mut self, name: &str, ctx: &egui::Context) {
        let a = &mut self.agents;
        a.reload_disk();
        a.expand_sent = false;
        a.draft = None;
        a.draft_new = false;
        a.preview = None;
        a.shown_run = None;
        self.status.clear();
        match name {
            "agents" => {
                a.selected = Some("high-cpu-investigator".to_owned());
                a.view = View::Result;
            }
            "agent-run" => {
                a.selected = Some("weekly-security-review".to_owned());
                a.view = View::Result;
                a.expand_sent = true;
            }
            "agent-editor" => {
                a.selected = Some("high-cpu-investigator".to_owned());
                a.view = View::Edit;
                if let Some(ag) = a.agent("high-cpu-investigator").cloned() {
                    let s = a.settings.clone();
                    let mut job = Job::new();
                    let ag2 = ag.clone();
                    job.start(ctx, move || Ok(agent_runner::preview(&ag2, &s)));
                    a.preview = Some(job);
                    a.draft = Some(ag);
                }
            }
            "agent-chat" => {
                a.chat.queued.push_back("Why is my PC slow right now?".to_owned());
                a.chat.queued.push_back("Is my PC secure?".to_owned());
            }
            "agent-chat-error" => {
                // Copilot picked on purpose, so the "not ready" bubble and its fix buttons show.
                a.chat.selected = Some(llm::ModelOption { kind: ProviderKind::Copilot, model: "auto".to_owned() });
                a.chat.chosen = true;
                a.chat.queued.push_back("Why is my PC slow right now?".to_owned());
            }
            "explain-chat" => {
                let r = crate::procs::ProcRow {
                    pid: 14212,
                    name: "chrome.exe".to_owned(),
                    cpu: 55.2,
                    mem_bytes: 2_900_000_000,
                    disk_bps: 1_200_000.0,
                };
                a.chat.queued_facts.push_back(crate::explain::process(&r, 14, 16 << 30));
            }
            "fix-it" => a.chat.queued.push_back("Why is my PC slow right now?".to_owned()),
            "know-chat" | "know-cloud" => {
                a.chat.msgs.clear();
                let (kind, model) =
                    if name == "know-chat" { (ProviderKind::Ollama, "gemma4:latest") } else { (ProviderKind::Copilot, "auto") };
                a.chat.selected = Some(llm::ModelOption { kind, model: model.to_owned() });
                a.chat.chosen = true;
                a.chat.queued.push_back("When does my car insurance renew, and what does it cost?".to_owned());
            }
            "crash-analyzer" => a.chat.queued.push_back(crate::chat_page::CRASH_QUESTION.to_owned()),
            "silent-speak" => {
                a.chat.silent.shot_open = true;
                a.chat.silent.turn_on(ctx);
            }
            _ => {}
        }
    }

    /// True when the page has finished loading for its picture.
    pub(crate) fn agents_shot_ready(&mut self, name: &str, _ctx: &egui::Context) -> bool {
        match name {
            "agent-chat" => {
                let c = &self.agents.chat;
                c.queued.is_empty() && c.pending.is_none() && c.msgs.len() >= 4
            }
            "agent-chat-error" => {
                let c = &self.agents.chat;
                c.queued.is_empty() && c.pending.is_none() && c.msgs.len() >= 2
            }
            "know-chat" | "know-cloud" => {
                let c = &self.agents.chat;
                c.queued.is_empty() && c.pending.is_none() && c.msgs.len() >= 2
            }
            "explain-chat" | "crash-analyzer" => {
                let c = &self.agents.chat;
                c.queued.is_empty() && c.queued_facts.is_empty() && c.pending.is_none() && c.msgs.len() >= 2
            }
            "fix-it" => {
                let c = &self.agents.chat;
                let answered = c.msgs.iter().any(|m| matches!(m.role, crate::chat_page::Role::Answer { .. }));
                let planned = c.msgs.iter().any(|m| matches!(m.role, crate::chat_page::Role::FixPlan));
                if answered && !planned && c.fixing.is_none() {
                    self.chat_suggest_fixes(_ctx);
                }
                planned
            }
            "silent-speak" => self.agents.chat.silent.frame.is_some(),
            "agent-editor" => self.agents.preview.as_ref().is_some_and(|j| j.ok().is_some()),
            _ => true,
        }
    }
}
