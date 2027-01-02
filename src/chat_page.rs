//! Chat with your PC: a simple chat window. Pick a model (everything that works on this PC is
//! listed and detected automatically), type a question, press Ask. The app chooses the read-only
//! data from the question, collects it, sends it and shows the answer in a bubble. How the data
//! was collected and exactly what was sent is under "Details" below each answer; the system
//! prompt is never shown unless someone opens that.
//!
//! Every failure becomes a friendly bubble with a button that fixes it (use a local model,
//! open AI providers, copy the install command, try again).

#![forbid(unsafe_code)]
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{self, text::LayoutJob, text::TextFormat, Align, Color32, FontId, Layout, RichText, Ui};

use crate::agent_runner::{self, FixPlan};
use crate::agents::{build_chat_prompt_with_history, tools_for_question_opt, Prompt, Redactor, Tool, ToolOutput};
use crate::explain::Facts;
use crate::icons as icon;
use crate::knowledge::{self, DocKind, Hit};
use crate::llm::{self, copilot, Detected, ModelOption, ProviderKind, Reply, Settings};
use crate::manage::Job;
use crate::theme::{self, caption, card, muted, notice, pill, primary_button, semi, ACCENT, AMBER, BORDER, CARD, GREEN, RED, TEXT, VIOLET};
use crate::{App, Tab};

/// Starter questions: (icon, short title, what it checks, the question asked).
const STARTERS: [(&str, &str, &str, &str); 6] = [
    (icon::LIGHTNING, "Why is my PC slow?", "Looks at CPU, memory and the busiest apps", "Why is my PC slow right now?"),
    (icon::SHIELD_CHECK, "Is my PC secure?", "Defender, firewall, updates and risky settings", "Is my PC secure?"),
    (icon::BANDAIDS, "Do I need to restart?", "Pending updates and restarts", "Do I need to restart for updates?"),
    (icon::WARNING, "What went wrong today?", "Errors in today's event logs", "What errors happened today?"),
    (icon::SIREN, "Why did my PC crash?", "Blue screens and unexpected restarts", CRASH_QUESTION),
    (icon::CALENDAR_DOTS, "Any suspicious tasks?", "Scheduled tasks that look out of place", "Which scheduled tasks look suspicious?"),
];

/// Used by the chip here and the Event Logs "Analyze crashes" button. The words "crash", "blue
/// screen" and "unexpected" make the app collect the crash and reliability data.
pub const CRASH_QUESTION: &str = "Why did my PC crash or restart? Analyze recent crashes and blue screens.";

/// Passages handed to the model for one question.
const FILE_PASSAGES: usize = 6;

const INSTALL_COMMAND: &str = "winget install GitHub.Copilot";

#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// Switch to this model and ask again.
    UseModel(ModelOption),
    OpenProviders,
    Retry,
    CopyInstall,
    /// Ask the model for fixes (only the allow-listed actions) for the last answer.
    SuggestFixes,
    /// Go to the page where proposed actions wait for approval.
    OpenApprovals,
    /// Allow file passages to be sent to the selected cloud model, for this session, and ask again.
    AllowFilesCloud,
    /// Turn "Use my files" off and ask again.
    FilesOff,
    /// Go to the Know my PC page.
    OpenKnow,
    /// Open (or show the folder of) an indexed file. Only indexed paths are ever opened.
    OpenSource(String, bool),
    /// Go to the page that shows a system document.
    OpenSystemDoc(String),
    /// Copy this answer to the clipboard.
    Copy(String),
    /// Start Ollama from its install folder, then ask again.
    StartOllama,
    /// Download this model with the Ollama on this PC, then ask again.
    PullModel(String),
    /// Ask the same question again (from an answer).
    AskAgain,
}

impl Fix {
    fn label_plain(&self) -> String {
        self.label(&Settings::default())
    }

    fn label(&self, s: &Settings) -> String {
        match self {
            Fix::UseModel(o) => format!(
                "{}  Use {} instead",
                icon::CHECK_CIRCLE,
                if s.is_cloud(o.kind) { o.label() } else { format!("local model {}", o.model) }
            ),
            Fix::OpenProviders => format!("{}  Open AI providers", icon::PLUGS_CONNECTED),
            Fix::Retry => format!("{}  Try again", icon::ARROW_CLOCKWISE),
            Fix::CopyInstall => format!("{}  Copy install command", icon::FILE_TEXT),
            Fix::SuggestFixes => format!("{}  Suggest fixes", icon::WRENCH),
            Fix::OpenApprovals => format!("{}  Open the approval queue", icon::SHIELD_CHECK),
            Fix::AllowFilesCloud => format!("{}  Send my file passages to the cloud model this session", icon::WARNING),
            Fix::FilesOff => format!("{}  Answer without my files", icon::EYE_SLASH),
            Fix::OpenKnow => format!("{}  Open Know my PC", icon::LAPTOP),
            Fix::OpenSource(_, false) => format!("{}  Open", icon::ARROW_SQUARE_OUT),
            Fix::OpenSource(_, true) => format!("{}  Show folder", icon::FOLDER_OPEN),
            Fix::OpenSystemDoc(_) => format!("{}  Open that page", icon::ARROW_RIGHT),
            Fix::Copy(_) => format!("{}  Copy", icon::COPY),
            Fix::StartOllama => format!("{}  Start Ollama and ask again", icon::PLAY),
            Fix::PullModel(m) => format!("{}  Download {m} and ask again", icon::DOWNLOAD_SIMPLE),
            Fix::AskAgain => format!("{}  Ask again", icon::ARROW_CLOCKWISE),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Details {
    pub tools: Vec<ToolOutput>,
    pub prompt_text: String,
    pub cloud: bool,
    pub redacted: bool,
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug)]
pub enum Role {
    User,
    Answer {
        secs: f32,
        demo: bool,
    },
    Problem,
    Note,
    /// Proposed fixes (see `Msg::plan`).
    FixPlan,
}

#[derive(Clone, Debug)]
pub struct Msg {
    pub id: u64,
    pub role: Role,
    pub title: String,
    pub text: String,
    pub meta: Option<(String, bool)>,
    pub fixes: Vec<Fix>,
    pub details: Option<Details>,
    pub plan: Option<Box<FixPlan>>,
    /// Passages from the owner's files that were given to the model (numbered from 1).
    pub sources: Vec<Hit>,
    /// The raw error behind a friendly problem message, under "Technical details".
    pub tech: Option<String>,
    /// A problem the owner has moved on from: drawn as one quiet line without buttons.
    pub stale: bool,
}

/// What the worker thread hands back: always the collected data, and the model's reply or error.
pub struct Asked {
    pub tools: Vec<ToolOutput>,
    pub prompt: Prompt,
    pub cloud: bool,
    pub redacted: bool,
    pub reply: Result<Reply, String>,
    pub secs: f32,
    /// Passages from the owner's files that went into the prompt.
    pub hits: Vec<Hit>,
    /// The file search failed (the question is then not answered from guesses).
    pub files_err: Option<String>,
}

pub struct Pending {
    pub started: Instant,
    pub job: Job<Asked>,
    pub option: ModelOption,
    /// The answer as it streams in, the current stage, and the Stop flag.
    pub live: llm::Live,
}

#[derive(Default)]
pub struct Chat {
    pub input: String,
    pub msgs: Vec<Msg>,
    pub selected: Option<ModelOption>,
    /// True once the owner picked a model, so detection never changes it under them.
    pub chosen: bool,
    pub pending: Option<Pending>,
    /// Data from the last question, reused for follow-ups that mention nothing new.
    pub last_outputs: Option<(Vec<ToolOutput>, Instant)>,
    /// Owner-chosen data (None = automatic).
    pub tools_manual: Option<Vec<Tool>>,
    pub queued: VecDeque<String>,
    /// "Explain this" requests from other pages, started once a model is ready.
    pub queued_facts: VecDeque<Facts>,
    /// The item of the last "Explain this", so Try again / Use model ask about it again.
    pub last_facts: Option<Facts>,
    /// A fix-it request in flight.
    pub fixing: Option<(Instant, Job<Box<FixPlan>>)>,
    /// Silent speak (Preview): camera state; off at every start.
    pub silent: crate::silent::Silent,
    /// "Use my files": answer from the Know my PC index. Switches on by itself once an index
    /// exists, until the owner touches the switch.
    pub files_on: bool,
    pub files_touched: bool,
    /// The owner agreed, for this session only, to send file passages to a cloud model.
    pub files_cloud_ok: bool,
    /// Start Ollama / download a model, shared with AI providers.
    pub setup: crate::ai_setup::Setup,
    next_id: u64,
    scroll_down: bool,
    input_id: Option<egui::Id>,
}

impl Chat {
    fn push(&mut self, role: Role, title: &str, text: String) -> &mut Msg {
        // Only the newest problem keeps its buttons; older ones were dealt with or skipped.
        for m in &mut self.msgs {
            if matches!(m.role, Role::Problem) {
                m.stale = true;
            }
        }
        self.next_id += 1;
        self.msgs.push(Msg {
            id: self.next_id,
            role,
            title: title.to_owned(),
            text,
            meta: None,
            fixes: Vec::new(),
            details: None,
            plan: None,
            sources: Vec::new(),
            tech: None,
            stale: false,
        });
        self.scroll_down = true;
        self.msgs.last_mut().expect("just pushed")
    }

    fn last_question(&self) -> Option<String> {
        self.msgs.iter().rev().find(|m| matches!(m.role, Role::User)).map(|m| m.text.clone())
    }

    /// Earlier (question, answer) pairs for follow-ups. Answers that were written from the owner's
    /// files are left out when `without_file_answers` (a request that goes to a cloud model without
    /// "Use my files": the owner has not agreed to file content leaving this PC, and an answer
    /// quotes and summarises the passages it was based on).
    fn history(&self, without_file_answers: bool) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut q: Option<&str> = None;
        for m in &self.msgs {
            match m.role {
                Role::User => q = Some(&m.text),
                Role::Answer { .. } => {
                    let skip = without_file_answers && answer_used_files(m);
                    if let Some(q) = q.take().filter(|_| !skip) {
                        out.push((q.to_owned(), m.text.clone()));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// True when passages of the owner's files were part of what this answer was written from.
pub fn answer_used_files(m: &Msg) -> bool {
    !m.sources.is_empty() || m.details.as_ref().is_some_and(|d| d.tools.iter().any(|t| t.tool == Tool::MyFiles))
}

/// "On this PC" or "Cloud".
pub fn where_label(settings: &Settings, kind: ProviderKind) -> (&'static str, bool) {
    if settings.is_cloud(kind) {
        ("Cloud", true)
    } else {
        ("On this PC", false)
    }
}

fn option_text(o: &ModelOption, s: &Settings) -> String {
    format!("{}  ·  {}", o.label(), where_label(s, o.kind).0)
}

/// What went wrong with a local model, from the error text (the texts come from `llm`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalTrouble {
    NotRunning,
    NoModel,
    TooSlow,
    Empty,
    Other,
}

pub fn local_trouble(err: &str) -> LocalTrouble {
    let e = err.to_ascii_lowercase();
    if e.contains("could not connect") || e.contains("could not reach") || e.contains("not running") || e.contains("refused") {
        LocalTrouble::NotRunning
    } else if e.contains("not installed")
        || e.contains("no models installed")
        || e.contains("model not found")
        || e.contains("choose an ollama model")
    {
        LocalTrouble::NoModel
    } else if e.contains("did not answer in time") || e.contains("timed out") || e.contains("stopped arriving") {
        LocalTrouble::TooSlow
    } else if e.contains("empty answer") {
        LocalTrouble::Empty
    } else {
        LocalTrouble::Other
    }
}

/// A plain-language problem for a failed request: title, text, fix buttons, and the raw error
/// for "Technical details" (None when the text already is the whole story).
pub fn friendly_problem(
    kind: ProviderKind,
    detected: Option<&Detected>,
    settings: &Settings,
    err: &str,
) -> (String, String, Vec<Fix>, Option<String>) {
    if kind == ProviderKind::Ollama && !settings.is_cloud(kind) {
        let other =
            |not: &str| detected.and_then(|d| d.options(settings).into_iter().find(|o| !settings.is_cloud(o.kind) && o.model != not));
        let tech = Some(err.to_owned()).filter(|e| !e.is_empty());
        let (title, text, fixes) = match local_trouble(err) {
            LocalTrouble::NotRunning => (
                "Ollama isn't running",
                "The engine that runs AI on this PC (Ollama) is not answering. Start it and the app asks your question again.",
                vec![Fix::StartOllama, Fix::Retry],
            ),
            LocalTrouble::NoModel => (
                "The model isn't downloaded yet",
                "The chosen model is not on this PC. Download the recommended small model, or pick one you already have.",
                std::iter::once(Fix::PullModel(crate::ai_setup::STARTER_MODEL.to_owned()))
                    .chain(other(settings.model_for(kind)).map(Fix::UseModel))
                    .collect(),
            ),
            LocalTrouble::TooSlow => (
                "The model took too long",
                "Loading a model the first time can take a minute or more, especially without a graphics card. Ask again (it is loaded now, so it is usually faster) or pick a smaller model.",
                std::iter::once(Fix::Retry).chain(other(settings.model_for(kind)).map(Fix::UseModel)).chain([Fix::OpenProviders]).collect(),
            ),
            LocalTrouble::Empty => (
                "The model sent back an empty answer",
                "Some models only “think” and then stop. Ask again, or pick another model.",
                std::iter::once(Fix::Retry).chain(other(settings.model_for(kind)).map(Fix::UseModel)).collect(),
            ),
            LocalTrouble::Other => (
                "The local model could not answer",
                "Something went wrong talking to Ollama on this PC. Ask again; if it keeps happening, check AI providers.",
                vec![Fix::Retry, Fix::OpenProviders],
            ),
        };
        return (title.to_owned(), text.to_owned(), fixes, tech);
    }
    let (title, text, fixes) = problem_for(kind, detected, settings, err);
    (title, text, fixes, None)
}

/// A friendly message and the buttons that fix it, for a provider that failed.
pub fn problem_for(kind: ProviderKind, detected: Option<&Detected>, settings: &Settings, err: &str) -> (String, String, Vec<Fix>) {
    let local = detected.and_then(|d| d.options(settings).into_iter().find(|o| !settings.is_cloud(o.kind) && o.kind != kind));
    let mut fixes = Vec::new();
    let (title, text) = match kind {
        ProviderKind::Copilot => {
            let status = detected.map(|d| d.copilot.clone());
            match status {
                Some(copilot::Status::Shim(_)) | Some(copilot::Status::NotFound) => fixes.push(Fix::CopyInstall),
                _ => {}
            }
            if let Some(l) = local {
                fixes.push(Fix::UseModel(l));
            }
            fixes.push(Fix::OpenProviders);
            let text = match &status {
                Some(s) if !s.ready() => s.summary(),
                _ => err.to_owned(),
            };
            ("GitHub Copilot is not ready".to_owned(), text)
        }
        ProviderKind::Ollama => {
            if let Some(d) = detected {
                if !d.ready(ProviderKind::Ollama) {
                    fixes.push(Fix::OpenProviders);
                }
            }
            fixes.insert(0, Fix::Retry);
            fixes.push(Fix::OpenProviders);
            fixes.dedup();
            ("The local model could not answer".to_owned(), err.to_owned())
        }
        ProviderKind::OpenAi => {
            fixes.push(Fix::OpenProviders);
            if let Some(l) = local {
                fixes.push(Fix::UseModel(l));
            }
            fixes.push(Fix::Retry);
            ("The cloud model could not answer".to_owned(), err.to_owned())
        }
    };
    (title, text, fixes)
}

// ---------------------------------------------------------------------------------------------
// Markdown-ish text
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Bold,
    Code,
}

/// Splits one line into plain, **bold** and `code` pieces. Unclosed markers stay as text.
pub fn spans(text: &str) -> Vec<(String, Style)> {
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**") {
            if let Some(end) = r.find("**").filter(|e| *e > 0) {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Style::Plain));
                }
                out.push((r[..end].to_owned(), Style::Bold));
                rest = &r[end + 2..];
                continue;
            }
        }
        if let Some(r) = rest.strip_prefix('`') {
            if let Some(end) = r.find('`').filter(|e| *e > 0) {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Style::Plain));
                }
                out.push((r[..end].to_owned(), Style::Code));
                rest = &r[end + 1..];
                continue;
            }
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            plain.push(c);
        }
        rest = chars.as_str();
    }
    if !plain.is_empty() {
        out.push((plain, Style::Plain));
    }
    out
}

fn inline_job(text: &str, size: f32, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for (t, st) in spans(text) {
        let (font, bg) = match st {
            Style::Plain => (FontId::proportional(size), Color32::TRANSPARENT),
            Style::Bold => (FontId::new(size, theme::semibold_family()), Color32::TRANSPARENT),
            Style::Code => (FontId::monospace(size - 1.0), theme::BG()),
        };
        job.append(&t, 0.0, TextFormat { font_id: font, color, background: bg, ..Default::default() });
    }
    job
}

fn list_marker(line: &str) -> Option<(String, &str)> {
    let t = line.trim_start();
    for b in ["- ", "* ", "• "] {
        if let Some(r) = t.strip_prefix(b) {
            return Some(("•".to_owned(), r));
        }
    }
    let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() && digits.len() <= 2 {
        if let Some(r) = t[digits.len()..].strip_prefix(". ").or_else(|| t[digits.len()..].strip_prefix(") ")) {
            return Some((format!("{digits}."), r));
        }
    }
    None
}

/// Headings, bullet and numbered lists, code blocks, **bold** and `code`.
pub fn markdown(ui: &mut Ui, text: &str) {
    ui.spacing_mut().item_spacing.y = 5.0;
    let mut code: Option<String> = None;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            match code.take() {
                Some(c) => code_block(ui, &c),
                None => code = Some(String::new()),
            }
            continue;
        }
        if let Some(c) = code.as_mut() {
            c.push_str(line);
            c.push('\n');
            continue;
        }
        let t = line.trim();
        if t.is_empty() {
            ui.add_space(3.0);
        } else if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("## ")).or_else(|| t.strip_prefix("# ")) {
            ui.add(egui::Label::new(RichText::new(h.replace("**", "")).family(theme::semibold_family()).size(15.0).color(TEXT())).wrap());
        } else if let Some((mark, rest)) = list_marker(line) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(6.0);
                ui.label(RichText::new(mark).color(ACCENT()));
                let w = ui.available_width();
                ui.add(egui::Label::new(inline_job(rest, 14.0, TEXT(), w)).wrap());
            });
        } else {
            let w = ui.available_width();
            ui.add(egui::Label::new(inline_job(t, 14.0, TEXT(), w)).wrap());
        }
    }
    if let Some(c) = code {
        code_block(ui, &c);
    }
}

fn code_block(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::BG())
        .stroke(egui::Stroke::new(1.0_f32, BORDER()))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text.trim_end()).monospace().size(12.5).color(TEXT())).wrap());
        });
}

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

impl App {
    pub(crate) fn agent_chat_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 12.0;
        self.agents.ensure_detected(ctx, false);
        self.ai_setup_poll(ctx);
        self.chat_poll();
        self.agents.chat.silent.poll();
        self.chat_pick_default();
        if !self.agents.chat.files_touched && self.know.know.has_index() {
            self.agents.chat.files_on = true;
        }
        let mut new_chat = false;
        let mut learn = false;
        theme::page_header(
            ui,
            icon::CHAT_CIRCLE_DOTS,
            "Chat with your PC",
            "Ask anything about this PC. The app looks at the right data and a model explains it.",
            |ui| {
                let has = !self.agents.chat.msgs.is_empty();
                if ui
                    .add_enabled(has, egui::Button::new(format!("{}  New chat", icon::PLUS)))
                    .on_hover_text("Clear this conversation and start again")
                    .clicked()
                {
                    new_chat = true;
                }
                learn = crate::ai_learn::how_button(ui, "How this works");
            },
        );
        if learn {
            self.open_ai_learn(crate::ai_learn::AiSection::Chat);
        }
        if new_chat {
            let c = &mut self.agents.chat;
            c.msgs.clear();
            c.last_outputs = None;
            c.last_facts = None;
            if let Some(p) = c.pending.take() {
                if let Ok(mut l) = p.live.lock() {
                    l.cancel = true;
                }
            }
            c.fixing = None;
            c.input.clear();
        }
        super::agents_page::demo_banner(ui);
        self.chat_model_bar(ui, ctx);
        let ready = self.ai_setup_card(ui, ctx);
        // A fix button ("Start Ollama and ask again", "Download … and ask again") finished.
        if self.agents.chat.setup.retry_when_ready
            && ready == crate::ai_setup::Readiness::Ready
            && !self.agents.detect.loading()
            && self.agents.chat.selected.is_some()
            && self.agents.chat.pending.is_none()
        {
            self.agents.chat.setup.retry_when_ready = false;
            self.chat_ask_last(ctx);
        }
        if self.agents.chat.msgs.is_empty()
            && self.agents.chat.pending.is_none()
            && self.agents.chat.queued.is_empty()
            && self.agents.chat.queued_facts.is_empty()
        {
            if let Some(q) = self.chat_starters(ui, ready == crate::ai_setup::Readiness::Ready) {
                if q.is_empty() {
                    self.agents.chat.input = "In my files, ".to_owned();
                    if let Some(id) = self.agents.chat.input_id {
                        ctx.memory_mut(|m| m.request_focus(id));
                    }
                } else {
                    self.chat_ask(q, true, ctx);
                }
            }
        }
        let mut fix: Option<Fix> = None;
        let settings = self.agents.settings.clone();
        // Borrowed for the frame (taken out and put back), not cloned: every answer carries its
        // prompt and its source passages, and a clone of all of them every frame is wasted work.
        let msgs = std::mem::take(&mut self.agents.chat.msgs);
        let last_answer = msgs.iter().rposition(|m| matches!(m.role, Role::Answer { .. }));
        let busy = self.agents.chat.pending.is_some() || self.agents.chat.fixing.is_some();
        for (i, m) in msgs.iter().enumerate() {
            if let Some(f) = chat_bubble(ui, m, &settings, last_answer == Some(i), busy) {
                fix = Some(f);
            }
        }
        self.agents.chat.msgs = msgs;
        if let Some((started, _)) = &self.agents.chat.fixing {
            let secs = started.elapsed().as_secs();
            let mut stop = false;
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(semi(format!("Working out fixes… {secs} s")));
                    ui.label(caption("Checking each idea against the allowed actions and the live PC. Nothing runs."));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(format!("{}  Stop", icon::STOP)).clicked() {
                            stop = true;
                        }
                    });
                });
            });
            ctx.request_repaint_after(Duration::from_millis(250));
            if stop {
                let c = &mut self.agents.chat;
                c.fixing = None;
                c.push(Role::Note, "", "Stopped. Any suggestion that still arrives is ignored.".to_owned());
            }
        }
        if let Some(p) = &self.agents.chat.pending {
            let secs = p.started.elapsed().as_secs();
            let label = p.option.label();
            let cloud = settings.is_cloud(p.option.kind);
            let (raw, stage) = p.live.lock().map(|l| (l.raw.clone(), l.stage)).unwrap_or_default();
            let shown = llm::strip_think(&raw);
            let stop = pending_bubble(ui, &label, cloud, stage, &shown, secs);
            ctx.request_repaint_after(Duration::from_millis(if stage == llm::Stage::Writing { 60 } else { 250 }));
            if stop {
                let c = &mut self.agents.chat;
                if let Some(p) = c.pending.take() {
                    if let Ok(mut l) = p.live.lock() {
                        l.cancel = true;
                    }
                    if shown.trim().is_empty() {
                        c.push(Role::Note, "", "Stopped.".to_owned());
                    } else {
                        let m = c.push(
                            Role::Answer { secs: p.started.elapsed().as_secs_f32(), demo: false },
                            "",
                            format!("{}\n\n(Stopped before the end.)", shown.trim()),
                        );
                        m.meta = Some((format!("{} · stopped", p.option.label()), cloud));
                    }
                }
            }
        }
        if let Some(f) = fix {
            self.chat_apply_fix(f, ctx);
        }
        self.chat_composer(ui, ctx);
        // Start the next queued request once a model is chosen (or detection finished, so a
        // missing model gets its friendly "no model" bubble instead of waiting forever).
        let idle = self.agents.chat.pending.is_none() && self.agents.chat.fixing.is_none();
        if idle && self.agents.chat.selected.is_some() {
            if let Some(q) = self.agents.chat.queued.pop_front() {
                self.chat_ask(&q, true, ctx);
            }
        }
        let idle = self.agents.chat.pending.is_none() && self.agents.chat.fixing.is_none();
        if idle && (self.agents.chat.selected.is_some() || self.agents.detected.is_some()) {
            if let Some(f) = self.agents.chat.queued_facts.pop_front() {
                self.chat_ask_with(&f.question(), Some(f), true, ctx);
            }
        }
        if std::mem::take(&mut self.agents.chat.scroll_down) {
            ui.scroll_to_cursor(Some(Align::BOTTOM));
        }
    }

    /// Takes the finished answer from the worker thread.
    fn chat_poll(&mut self) {
        self.chat_poll_fixes();
        let settings = self.agents.settings.clone();
        let detected = self.agents.detected.clone();
        let c = &mut self.agents.chat;
        let Some(p) = &mut c.pending else { return };
        p.job.poll();
        if p.job.loading() {
            return;
        }
        let option = p.option.clone();
        let result = p.job.data.take();
        c.pending = None;
        match result {
            Some(Ok(a)) => {
                if let Some(e) = a.files_err.clone() {
                    let m = c.push(Role::Problem, "Could not search your files", e);
                    m.fixes = vec![Fix::Retry, Fix::FilesOff, Fix::OpenKnow];
                    return;
                }
                let kept: Vec<ToolOutput> = a.tools.iter().filter(|t| t.tool != Tool::MyFiles).cloned().collect();
                if kept.iter().any(|t| t.ok) {
                    c.last_outputs = Some((kept, Instant::now()));
                }
                let details = Details {
                    tools: a.tools.clone(),
                    prompt_text: a.prompt.as_text(),
                    cloud: a.cloud,
                    redacted: a.redacted,
                    provider: option.kind.label().to_owned(),
                    model: option.model.clone(),
                };
                match a.reply {
                    Ok(r) => {
                        let demo = r.demo;
                        let all_failed = !a.tools.is_empty() && a.tools.iter().all(|t| !t.ok);
                        let mut text = r.text.trim().to_owned();
                        if all_failed {
                            text =
                                format!("I could not collect any data from this PC, so this answer is not based on real data.\n\n{text}");
                        }
                        let m = c.push(Role::Answer { secs: a.secs, demo }, "", text);
                        m.meta = Some((format!("{} · {}", r.provider, r.model), a.cloud));
                        m.details = Some(details);
                        m.sources = a.hits;
                    }
                    Err(e) if e == llm::STOPPED => {}
                    Err(e) => {
                        let (title, text, fixes, tech) = friendly_problem(option.kind, detected.as_ref(), &settings, &e);
                        let text = if matches!(option.kind, ProviderKind::Copilot) && detected.as_ref().is_some_and(|d| d.copilot.ready()) {
                            e
                        } else {
                            text
                        };
                        let m = c.push(Role::Problem, &title, text);
                        m.fixes = fixes;
                        m.tech = tech;
                        m.details = Some(details);
                    }
                }
            }
            Some(Err(e)) => {
                let m = c.push(Role::Problem, "Something went wrong", e);
                m.fixes = vec![Fix::Retry, Fix::OpenProviders];
            }
            None => {
                let m = c.push(Role::Problem, "Something went wrong", "The request ended without a result.".to_owned());
                m.fixes = vec![Fix::Retry, Fix::OpenProviders];
            }
        }
    }

    /// "Explain this" from another page: opens Chat and asks about the item.
    pub(crate) fn explain(&mut self, f: Facts) {
        self.tab = Tab::AgentChat;
        self.agents.chat.queued_facts.push_back(f);
    }

    /// "Analyze crashes" from the Event Logs page.
    pub(crate) fn analyze_crashes(&mut self) {
        self.tab = Tab::AgentChat;
        self.agents.chat.queued.push_back(CRASH_QUESTION.to_owned());
    }

    /// Takes a finished fix-it suggestion from its worker thread.
    fn chat_poll_fixes(&mut self) {
        let c = &mut self.agents.chat;
        let Some((_, job)) = &mut c.fixing else { return };
        job.poll();
        if job.loading() {
            return;
        }
        let result = job.data.take();
        c.fixing = None;
        match result {
            Some(Ok(plan)) => {
                let m = c.push(Role::FixPlan, "", String::new());
                m.plan = Some(plan);
            }
            Some(Err(e)) => {
                let (title, text) = ("Could not work out fixes", e);
                let m = c.push(Role::Problem, title, text);
                m.fixes = vec![Fix::SuggestFixes, Fix::OpenProviders];
            }
            None => {
                let m = c.push(Role::Problem, "Could not work out fixes", "The request ended without a result.".to_owned());
                m.fixes = vec![Fix::SuggestFixes];
            }
        }
    }

    /// Chooses the model once detection has finished (and again if the chosen one vanished).
    fn chat_pick_default(&mut self) {
        let Some(d) = self.agents.detected.clone() else { return };
        let settings = self.agents.settings.clone();
        let opts = d.options(&settings);
        let c = &mut self.agents.chat;
        let still_there = c.selected.as_ref().is_some_and(|s| c.chosen || opts.contains(s));
        if !still_there {
            c.selected = d.best(&settings);
            c.chosen = false;
        }
    }

    fn chat_model_bar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let settings = self.agents.settings.clone();
        let detected = self.agents.detected.clone();
        let detecting = self.agents.detect.loading();
        let mut refresh = false;
        let mut open_providers = false;
        let mut pick: Option<ModelOption> = None;
        let selected = self.agents.chat.selected.clone();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(semi("Model"));
                let text = selected.as_ref().map_or_else(|| "No model available".to_owned(), |o| option_text(o, &settings));
                egui::ComboBox::from_id_salt("chat_model").selected_text(text).width(340.0).show_ui(ui, |ui| {
                    if let Some(d) = &detected {
                        let opts = d.options(&settings);
                        for o in &opts {
                            let is = selected.as_ref() == Some(o);
                            if ui.selectable_label(is, option_text(o, &settings)).clicked() {
                                pick = Some(o.clone());
                            }
                        }
                        for k in ProviderKind::ALL {
                            if let Some(why) = d.problem(k) {
                                if opts.iter().all(|o| o.kind != k) {
                                    ui.add_enabled(
                                        false,
                                        egui::Label::new(RichText::new(format!("{}  ·  not ready", k.label())).color(theme::FAINT())),
                                    )
                                    .on_disabled_hover_text(why);
                                }
                            }
                        }
                    } else {
                        ui.label(muted("Looking for models…"));
                    }
                });
                if let Some(o) = &selected {
                    let (w, cloud) = where_label(&settings, o.kind);
                    pill(ui, Some(if cloud { icon::GLOBE_SIMPLE } else { icon::LAPTOP }), w, if cloud { AMBER() } else { GREEN() });
                    let redact = settings.redact_for(o.kind, None);
                    if cloud || redact {
                        pill(
                            ui,
                            None,
                            if redact { "Personal details hidden" } else { "Sent as is" },
                            if redact { GREEN() } else { AMBER() },
                        );
                    }
                }
                if detecting {
                    crate::theme::spinner(ui);
                    ui.label(caption("Looking for models…"));
                } else if ui
                    .button(format!("{}  Refresh", icon::ARROW_CLOCKWISE))
                    .on_hover_text("Look again for Ollama models and Copilot")
                    .clicked()
                {
                    refresh = true;
                }
                if ui.button(format!("{}  AI providers", icon::PLUGS_CONNECTED)).clicked() {
                    open_providers = true;
                }
            });
        });
        if let Some(o) = pick {
            let c = &mut self.agents.chat;
            c.selected = Some(o);
            c.chosen = true;
        }
        if refresh {
            self.agents.ensure_detected(ctx, true);
        }
        if open_providers {
            self.tab = Tab::AgentSettings;
        }
    }

    fn chat_composer(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let settings = self.agents.settings.clone();
        let input_id = *self.agents.chat.input_id.get_or_insert_with(|| egui::Id::unique("chat_input"));
        let has_msgs = !self.agents.chat.msgs.is_empty();
        let busy = self.agents.chat.pending.is_some() || self.agents.chat.fixing.is_some();
        let can_ask = self.agents.chat.selected.is_some() && !busy;
        // Enter asks, Shift+Enter adds a line. Consume the key before the editor sees it.
        let focused = ctx.memory(|m| m.has_focus(input_id));
        let enter = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let mut ask = false;
        let mut chip: Option<&str> = None;
        let mut open_know = false;
        card(ui, |ui| {
            let c = &mut self.agents.chat;
            ui.add(
                egui::TextEdit::multiline(&mut c.input)
                    .id(input_id)
                    .hint_text(if can_ask || busy {
                        "Ask about this PC, for example: why is my PC slow right now?"
                    } else {
                        "Set up a model above to start asking"
                    })
                    .char_limit(2_000)
                    .desired_rows(if has_msgs { 2 } else { 3 })
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(15.0)),
            );
            if has_msgs {
                ui.horizontal_wrapped(|ui| {
                    ui.label(caption("Try:"));
                    for (_, title, _, q) in STARTERS.iter().take(5) {
                        if ui.small_button(*title).on_hover_text(*q).clicked() {
                            chip = Some(q);
                        }
                    }
                });
            }
            if files_row(ui, c, &self.know.know, &settings) {
                open_know = true;
            }
            ui.horizontal(|ui| {
                let auto = match &c.tools_manual {
                    Some(t) => t.clone(),
                    None => tools_for_question_opt(&c.input).unwrap_or_else(|| vec![Tool::SystemSnapshot, Tool::TopProcesses]),
                };
                let mut looks: Vec<&str> = auto.iter().map(|t| t.label()).collect();
                if wants_files(c.files_on, c.files_touched, self.know.know.has_index(), &c.input) {
                    looks.insert(0, "Your files (Know my PC)");
                }
                ui.label(caption(format!(
                    "Looks at: {}{}",
                    looks.join(", "),
                    if c.tools_manual.is_some() { " (chosen by you)" } else { "" }
                )));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ok = can_ask && !c.input.trim().is_empty();
                    if primary_button(ui, ok, format!("{}   Ask", icon::PAPER_PLANE_RIGHT)).clicked() {
                        ask = true;
                    }
                    ui.label(caption("Enter to ask · Shift+Enter for a new line"));
                });
            });
            egui::CollapsingHeader::new(RichText::new("Advanced: choose the data yourself").size(theme::CAPTION).color(theme::MUTED()))
                .id_salt("chat_adv")
                .default_open(false)
                .show(ui, |ui| {
                    ui.label(caption("Normally the app picks data from your question. Tick boxes here to decide instead."));
                    let mut cur = c.tools_manual.clone().unwrap_or_else(|| {
                        tools_for_question_opt(&c.input).unwrap_or_else(|| vec![Tool::SystemSnapshot, Tool::TopProcesses])
                    });
                    let mut changed = false;
                    ui.horizontal_wrapped(|ui| {
                        for t in Tool::ALL.iter().filter(|t| **t != Tool::HealthReport) {
                            let mut on = cur.contains(t);
                            if ui.checkbox(&mut on, t.label()).on_hover_text(t.detail()).changed() {
                                changed = true;
                                if on {
                                    cur.push(*t);
                                } else {
                                    cur.retain(|x| x != t);
                                }
                            }
                        }
                    });
                    if changed {
                        cur.sort();
                        cur.dedup();
                        c.tools_manual = Some(cur);
                    }
                    if c.tools_manual.is_some() && ui.small_button("Back to automatic").clicked() {
                        c.tools_manual = None;
                    }
                });
        });
        let _ = &settings;
        if open_know {
            self.tab = Tab::Knowledge;
        }
        self.chat_silent_panel(ui, ctx);
        if let Some(s) = chip {
            self.agents.chat.input = s.to_owned();
            ask = can_ask;
        }
        if (ask || (enter && can_ask)) && !self.agents.chat.input.trim().is_empty() {
            let q = std::mem::take(&mut self.agents.chat.input);
            self.chat_ask(q.trim(), true, ctx);
            ctx.memory_mut(|m| m.request_focus(input_id));
        }
    }

    /// "Silent speak (Preview)": opt-in camera view. No recognition model is included, so this
    /// says so plainly and never puts anything in the Ask box that was not recognised.
    fn chat_silent_panel(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        use crate::silent::State;
        let c = &mut self.agents.chat;
        let active = c.silent.camera_active();
        let mut want_on = c.silent.enabled;
        let mut stop = false;
        let mut retry = false;
        egui::CollapsingHeader::new(
            RichText::new(format!("{}  Silent speak (Preview){}", icon::CAMERA, if active { "  ·  Camera on" } else { "" })).size(13.0).color(if active { RED() } else { theme::MUTED() }).family(theme::semibold_family()),
        )
        .id_salt("chat_silent")
        .default_open(false)
        .open(c.silent.shot_open.then_some(true))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal_wrapped(|ui| {
                pill(ui, None, "Preview", AMBER());
                if !active {
                    pill(ui, None, "Camera is off until you turn it on", GREEN());
                }
                pill(ui, None, "Stays on this PC", GREEN());
                if !c.silent.recognizer_available() {
                    pill(ui, None, "Recognition: not available yet", AMBER());
                }
            });
            ui.add(egui::Label::new(muted("Mouth a question to your camera instead of typing it. In this preview the camera view works but nothing is recognised yet, so it cannot fill the Ask box. Text it recognises in future builds will only fill the Ask box for you to check; it is never sent until you press Ask.")).wrap());
            ui.add(egui::Label::new(caption(c.silent.recognizer_status())).wrap());
            let state = c.silent.state.clone();
            ui.horizontal(|ui| {
                if ui.checkbox(&mut want_on, "Turn on my camera (this session only)").changed() && !want_on {
                    stop = true;
                }
                if matches!(state, State::On(_) | State::Starting) && ui.button(format!("{}  Stop", icon::STOP)).clicked() {
                    stop = true;
                }
            });
            match &state {
                State::On(name) => {
                    pill(ui, Some(icon::CAMERA), &format!("Camera on · {name}"), RED());
                }
                State::Starting => {
                    pill(ui, Some(icon::CAMERA), "Camera starting…", RED());
                }
                State::Stopping(_) => {
                    pill(ui, Some(icon::CAMERA_SLASH), "Stopping the camera…", AMBER());
                    if c.silent.stop_is_slow() {
                        ui.add(egui::Label::new(caption("The camera is slow to release. It closes when the app closes at the latest.")).wrap());
                    }
                }
                State::Failed(e) => {
                    ui.add(egui::Label::new(RichText::new(format!("{}  {e}", icon::WARNING)).color(RED())).wrap());
                    retry = ui.button("Try again").clicked();
                }
                State::Off => {}
            }
            if let Some(f) = &c.silent.frame {
                let img = egui::ColorImage::from_rgba_unmultiplied([f.w, f.h], &f.rgba);
                match &mut c.silent.texture {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => c.silent.texture = Some(ctx.load_texture("silent_preview", img, egui::TextureOptions::LINEAR)),
                }
            }
            if let Some(t) = &c.silent.texture {
                let r = t.resolution_vec2();
                let size = egui::vec2(256.0, 256.0 * r.y / r.x.max(1.0));
                ui.add(egui::Image::new((t.id(), size)).corner_radius(egui::CornerRadius::same(10)));
                ui.label(caption("Live preview (mirrored). Only a small copy is kept in memory; nothing is recorded or sent."));
            }
            ui.add(egui::Label::new(caption("This feature does not use the network and writes no files. The camera turns off when you press Stop, leave this page or close the app. Windows also shows its own camera indicator.")).wrap());
        });
        if c.silent.camera_active() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if stop {
            c.silent.turn_off();
        } else if (want_on && !c.silent.enabled && !c.silent.camera_active()) || retry {
            c.silent.turn_on(ctx);
        }
        // Recognised text (never produced in this build) only fills the Ask box.
        if let Some(t) = c.silent.heard.take() {
            c.input = t;
        }
    }

    /// Starts one question: checks the model is usable, then collects data and asks on a worker.
    pub(crate) fn chat_ask(&mut self, question: &str, add_user: bool, ctx: &egui::Context) {
        self.agents.chat.last_facts = None;
        self.chat_ask_with(question, None, add_user, ctx);
    }

    /// `facts` is an "Explain this" item: it replaces the automatic data and goes into the
    /// prompt as a fenced data block, like any other tool output.
    pub(crate) fn chat_ask_with(&mut self, question: &str, facts: Option<Facts>, add_user: bool, ctx: &egui::Context) {
        let settings = self.agents.settings.clone();
        let detected = self.agents.detected.clone();
        let know = self.know.know.clone();
        let c = &mut self.agents.chat;
        if add_user {
            c.push(Role::User, "", facts.as_ref().map_or_else(|| question.to_owned(), Facts::bubble));
        }
        if facts.is_some() {
            c.last_facts = facts.clone();
        }
        let Some(option) = c.selected.clone() else {
            let installed = crate::heal_ops::ollama_installed().is_some() || c.setup.shot_installed == Some(true);
            let (text, fixes) = match crate::ai_setup::readiness(detected.as_ref(), &settings, installed) {
                crate::ai_setup::Readiness::Stopped => (
                    "Ollama, the engine that runs AI on this PC, is installed but not running.",
                    vec![Fix::StartOllama, Fix::OpenProviders],
                ),
                crate::ai_setup::Readiness::NoModel => (
                    "Ollama is running but has no model yet. The recommended one is small and free.",
                    vec![Fix::PullModel(crate::ai_setup::STARTER_MODEL.to_owned()), Fix::OpenProviders],
                ),
                _ => (
                    "Follow the setup card above (free, runs on this PC), or connect a cloud model in AI providers.",
                    vec![Fix::OpenProviders],
                ),
            };
            let m = c.push(Role::Problem, "No AI model is ready yet", text.to_owned());
            m.fixes = fixes;
            return;
        };
        if option.kind == ProviderKind::Copilot {
            if let Some(d) = &detected {
                if !d.copilot.ready() {
                    let (title, text, fixes) = problem_for(ProviderKind::Copilot, detected.as_ref(), &settings, "");
                    let m = c.push(Role::Problem, &title, text);
                    m.fixes = fixes;
                    return;
                }
            }
        }
        let use_files = facts.is_none() && wants_files(c.files_on, c.files_touched, know.has_index(), question);
        if use_files && settings.is_cloud(option.kind) && !c.files_cloud_ok {
            let m = c.push(
                Role::Problem,
                "Your files would leave this PC",
                format!(
                    "“Use my files” is on and {} is a cloud model. Sending your question means sending the best-matching passages of your files to it (with personal details hidden). Choose a model on this PC, answer without your files, or allow it for this session only.",
                    option.label()
                ),
            );
            let local = detected.as_ref().and_then(|d| d.options(&settings).into_iter().find(|o| !settings.is_cloud(o.kind)));
            m.fixes = local.map(Fix::UseModel).into_iter().chain([Fix::FilesOff, Fix::AllowFilesCloud]).collect();
            return;
        }
        let tools =
            if facts.is_some() { Some(vec![Tool::Selected]) } else { c.tools_manual.clone().or_else(|| tools_for_question_opt(question)) };
        let reuse = if tools.is_none() && !use_files {
            c.last_outputs.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(300)).map(|(o, _)| o.clone())
        } else {
            None
        };
        let tools = tools.unwrap_or_else(|| if use_files { Vec::new() } else { vec![Tool::SystemSnapshot, Tool::TopProcesses] });
        let history = c.history(settings.is_cloud(option.kind) && !use_files);
        let s = settings.with_model(option.kind, &option.model);
        let kind = option.kind;
        let q = question.to_owned();
        let know_h = use_files.then(|| know.clone());
        let live: llm::Live = std::sync::Arc::default();
        let live_w = std::sync::Arc::clone(&live);
        let mut job = Job::new();
        job.start(ctx, move || {
            let t0 = Instant::now();
            let mut outputs = match (&facts, reuse) {
                (Some(f), _) => vec![ToolOutput { tool: Tool::Selected, ok: true, text: f.text.clone(), millis: 0 }],
                (None, Some(o)) => o,
                (None, None) => agent_runner::gather(&tools).0,
            };
            let cloud = s.is_cloud(kind);
            // File passages never go to a cloud model without redaction.
            let redacted = redact_for_files(s.redact_for(kind, None), cloud, know_h.is_some());
            let mut hits = Vec::new();
            if let Some(k) = &know_h {
                if let Ok(mut l) = live_w.lock() {
                    l.stage = llm::Stage::SearchingFiles;
                }
                let t1 = Instant::now();
                match k.search(&s.ollama, &q, FILE_PASSAGES) {
                    Ok(h) => {
                        let text = if h.is_empty() {
                            "(no passage in the indexed files matched this question)".to_owned()
                        } else {
                            knowledge::passages_text(&h)
                        };
                        outputs.push(ToolOutput { tool: Tool::MyFiles, ok: true, text, millis: t1.elapsed().as_millis() as u64 });
                        hits = h;
                    }
                    Err(e) => {
                        let prompt = Prompt { system: String::new(), user: String::new() };
                        let reply = Err(e.clone());
                        return Ok(Asked {
                            tools: outputs,
                            prompt,
                            cloud,
                            redacted,
                            reply,
                            secs: t0.elapsed().as_secs_f32(),
                            hits,
                            files_err: Some(e),
                        });
                    }
                }
            }
            let r = Redactor::for_this_pc();
            let prompt = build_chat_prompt_with_history(&q, &history, &outputs, redacted.then_some(&r));
            let reply = llm::complete_live(&s, kind, &prompt, &live_w);
            Ok(Asked { tools: outputs, prompt, cloud, redacted, reply, secs: t0.elapsed().as_secs_f32(), hits, files_err: None })
        });
        c.pending = Some(Pending { started: Instant::now(), job, option, live });
        c.scroll_down = true;
    }

    /// Asks the last question again (about the same item, for "Explain this").
    fn chat_ask_last(&mut self, ctx: &egui::Context) {
        let c = &self.agents.chat;
        let Some(q) = c.last_question() else { return };
        match c.last_facts.clone().filter(|f| f.bubble() == q) {
            Some(f) => self.chat_ask_with(&f.question(), Some(f), false, ctx),
            None => self.chat_ask(&q, false, ctx),
        }
    }

    /// Fix-it: ask the model for fixes for the last question. Only the allow-listed actions can
    /// come out; they are checked against the live PC and queued for the owner's approval.
    pub(crate) fn chat_suggest_fixes(&mut self, ctx: &egui::Context) {
        let settings = self.agents.settings.clone();
        let store = self.agents.store.clone();
        let c = &mut self.agents.chat;
        let Some(option) = c.selected.clone() else { return };
        if c.fixing.is_some() || c.pending.is_some() {
            return;
        }
        // No fix proposals from an answer that was written from file text: the passages are
        // untrusted, so nothing built on them may reach the approval queue.
        if c.msgs.iter().rev().find(|m| matches!(m.role, Role::Answer { .. })).is_some_and(answer_used_files) {
            return;
        }
        let question = c.last_facts.as_ref().map(|f| f.question()).or_else(|| c.last_question()).unwrap_or_default();
        let prior = c.last_outputs.as_ref().map(|(o, _)| o.clone()).unwrap_or_default();
        let s = settings.with_model(option.kind, &option.model);
        let kind = option.kind;
        let mut job = Job::new();
        job.start(ctx, move || agent_runner::suggest_fixes(&s, kind, &question, &prior, &store).map(Box::new));
        c.fixing = Some((Instant::now(), job));
        c.scroll_down = true;
    }

    fn chat_apply_fix(&mut self, f: Fix, ctx: &egui::Context) {
        match f {
            Fix::OpenProviders => self.tab = Tab::AgentSettings,
            Fix::CopyInstall => {
                ctx.copy_text(INSTALL_COMMAND.to_owned());
                self.status = format!("Copied: {INSTALL_COMMAND} — paste it into Terminal, then sign in under AI providers");
            }
            Fix::UseModel(o) => {
                let c = &mut self.agents.chat;
                c.selected = Some(o);
                c.chosen = true;
                self.chat_ask_last(ctx);
            }
            Fix::Retry => self.chat_ask_last(ctx),
            Fix::SuggestFixes => self.chat_suggest_fixes(ctx),
            Fix::OpenApprovals => self.tab = Tab::Agents,
            Fix::AllowFilesCloud => {
                self.agents.chat.files_cloud_ok = true;
                self.chat_ask_last(ctx);
            }
            Fix::FilesOff => {
                let c = &mut self.agents.chat;
                c.files_on = false;
                c.files_touched = true;
                self.chat_ask_last(ctx);
            }
            Fix::OpenKnow => self.tab = Tab::Knowledge,
            Fix::OpenSource(p, reveal) => self.open_source(&p, reveal),
            Fix::OpenSystemDoc(p) => {
                if let Some(t) = crate::know_page::system_tab(&p) {
                    self.tab = t;
                }
            }
            Fix::Copy(text) => {
                ctx.copy_text(text);
                self.status = "Answer copied".to_owned();
            }
            Fix::StartOllama => self.ai_start_ollama(ctx, true),
            Fix::PullModel(m) => self.ai_pull_model(ctx, &m, true),
            Fix::AskAgain => self.chat_ask_last(ctx),
        }
    }
}

/// Whether a question is answered from the Know my PC index. While "Use my files" is on by itself
/// (the owner never touched it), questions about the PC itself (slow, secure, crashes…) use only
/// live PC data, so their answers can still offer fixes; everything else uses the files. Once the
/// owner sets the switch, it decides.
pub fn wants_files(files_on: bool, touched: bool, has_index: bool, question: &str) -> bool {
    files_on && has_index && (touched || tools_for_question_opt(question).is_none())
}

/// Personal details are always hidden when file passages go to a cloud model, whatever the setting.
pub fn redact_for_files(setting: bool, cloud: bool, files: bool) -> bool {
    setting || (cloud && files)
}

/// The "Use my files" switch under the Ask box. True when the owner wants the Know my PC page.
fn files_row(ui: &mut Ui, c: &mut Chat, know: &knowledge::Knowledge, settings: &Settings) -> bool {
    let has = know.has_index();
    let stats = know.stats();
    let mut open_know = false;
    ui.horizontal_wrapped(|ui| {
        let mut on = c.files_on && has;
        let r = ui.add_enabled(has, egui::Checkbox::new(&mut on, "Use my files"));
        if r.changed() {
            c.files_on = on;
            c.files_touched = true;
        }
        r.on_hover_text("Answer from the files and system facts you indexed in Know my PC. The best-matching passages are given to the model as data, and it cites them as [1], [2].");
        if has {
            ui.label(caption(format!("{} passages from {} files and {} system documents", stats.chunks, stats.files, stats.system)));
            if c.files_on && !c.files_touched {
                ui.label(caption("· automatic: questions about the PC itself use live PC data")).on_hover_text("Tick or untick the box to decide yourself for every question.");
            }
            let cloud = c.selected.as_ref().is_some_and(|o| settings.is_cloud(o.kind));
            if c.files_on && cloud {
                pill(ui, Some(icon::WARNING), if c.files_cloud_ok { "Cloud model: passages leave this PC (allowed this session)" } else { "Cloud model: you will be asked before passages leave this PC" }, AMBER());
            }
        } else {
            ui.label(caption("Nothing is indexed yet."));
            if ui.small_button("Set up Know my PC").clicked() {
                open_know = true;
            }
        }
    });
    open_know
}

/// The passages an answer was based on, as numbered sources with Open / Show folder buttons.
/// Numbers the model cited that were never given to it are called out.
fn sources_ui(ui: &mut Ui, m: &Msg) -> Option<Fix> {
    let cited = knowledge::cited_numbers(&m.text);
    let shown: Vec<&Hit> =
        if cited.is_empty() { m.sources.iter().collect() } else { m.sources.iter().filter(|h| cited.contains(&h.n)).collect() };
    let unknown: Vec<String> = cited.iter().filter(|n| !m.sources.iter().any(|h| h.n == **n)).map(|n| format!("[{n}]")).collect();
    let mut pressed = None;
    ui.separator();
    ui.label(caption(if cited.is_empty() { "Passages searched (the answer cited none of them)" } else { "Sources" }));
    for h in shown {
        ui.horizontal_wrapped(|ui| {
            pill(ui, None, &format!("[{}]", h.n), VIOLET());
            ui.label(semi(crate::safety::clip_text(&h.title, 80)));
            match h.kind {
                DocKind::File => {
                    ui.label(RichText::new(crate::safety::clip_text(&h.path, 110)).monospace().size(11.5).color(theme::MUTED()));
                    if crate::cmd::can_open_file(&h.path) && ui.small_button(Fix::OpenSource(String::new(), false).label_plain()).clicked()
                    {
                        pressed = Some(Fix::OpenSource(h.path.clone(), false));
                    }
                    if ui.small_button(Fix::OpenSource(String::new(), true).label_plain()).clicked() {
                        pressed = Some(Fix::OpenSource(h.path.clone(), true));
                    }
                }
                DocKind::System => {
                    ui.label(caption("system facts"));
                    if crate::know_page::system_tab(&h.path).is_some()
                        && ui.small_button(Fix::OpenSystemDoc(String::new()).label_plain()).clicked()
                    {
                        pressed = Some(Fix::OpenSystemDoc(h.path.clone()));
                    }
                }
            }
        });
    }
    if !unknown.is_empty() {
        ui.label(
            RichText::new(format!(
                "{}  The answer cites {} which was not among the passages found, so do not trust that part.",
                icon::WARNING,
                unknown.join(", ")
            ))
            .size(theme::CAPTION)
            .color(AMBER()),
        );
    }
    pressed
}

/// One message. Returns a fix button the owner pressed.
fn chat_bubble(ui: &mut Ui, m: &Msg, settings: &Settings, last_answer: bool, busy: bool) -> Option<Fix> {
    let mut pressed = None;
    match &m.role {
        Role::User => {
            let full = ui.available_width();
            ui.horizontal(|ui| {
                ui.add_space(full * 0.22);
                egui::Frame::new()
                    .fill(ACCENT().gamma_multiply(0.20))
                    .stroke(egui::Stroke::new(1.0_f32, ACCENT().gamma_multiply(0.5)))
                    .corner_radius(egui::CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(full * 0.78 - 30.0);
                        ui.add(egui::Label::new(RichText::new(&m.text).size(theme::BODY).color(TEXT())).wrap());
                    });
            });
        }
        Role::Note => {
            ui.vertical_centered(|ui| ui.label(caption(&m.text)));
        }
        Role::Answer { secs, demo } => {
            egui::Frame::new()
                .fill(CARD())
                .stroke(egui::Stroke::new(1.0_f32, BORDER()))
                .corner_radius(egui::CornerRadius::same(14))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal_wrapped(|ui| {
                        theme::icon_badge(ui, icon::SPARKLE, VIOLET(), 26.0);
                        if let Some((who, cloud)) = &m.meta {
                            ui.label(semi(who.clone()));
                            pill(ui, None, if *cloud { "Cloud" } else { "On this PC" }, if *cloud { AMBER() } else { GREEN() });
                        }
                        if *demo {
                            pill(ui, Some(icon::SPARKLE), crate::agent_demo::LABEL, VIOLET());
                        }
                        ui.label(caption(format!("{secs:.1} s")));
                    });
                    markdown(ui, &m.text);
                    if !m.sources.is_empty() {
                        if let Some(f) = sources_ui(ui, m) {
                            pressed = Some(f);
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(Fix::Copy(String::new()).label(settings)).on_hover_text("Copy this answer").clicked() {
                            pressed = Some(Fix::Copy(m.text.clone()));
                        }
                        if last_answer && m.details.is_some() {
                            if ui.add_enabled(!busy, egui::Button::new(Fix::AskAgain.label(settings)).small()).clicked() {
                                pressed = Some(Fix::AskAgain);
                            }
                            if answer_used_files(m) {
                                ui.label(caption("No fixes for answers from your files (file text is not trusted to suggest actions)."));
                            } else if ui
                                .add_enabled(!busy, egui::Button::new(Fix::SuggestFixes.label(settings)).small())
                                .on_hover_text("The model proposes fixes, picked only from the allowed actions (lower a process's priority, restart a non-protected service). Nothing runs until you approve it.")
                                .clicked()
                            {
                                pressed = Some(Fix::SuggestFixes);
                            }
                        }
                    });
                    ui.label(caption("AI answers can be wrong. Nothing on this PC changes unless you approve it."));
                    if let Some(d) = &m.details {
                        details_ui(ui, m.id, d, settings);
                    }
                });
        }
        Role::FixPlan => {
            if let Some(p) = &m.plan {
                if fix_plan_ui(ui, m.id, p, settings) {
                    pressed = Some(Fix::OpenApprovals);
                }
            }
        }
        Role::Problem if m.stale => {
            ui.label(RichText::new(format!("{}  {}", icon::WARNING, m.title)).size(12.5).color(theme::MUTED()));
        }
        Role::Problem => {
            notice(ui, RED(), |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(RichText::new(format!("{}  {}", icon::WARNING, m.title)).color(RED()).family(theme::semibold_family()));
                ui.add(egui::Label::new(RichText::new(&m.text).color(TEXT())).wrap());
                if !m.fixes.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (i, f) in m.fixes.iter().enumerate() {
                            let label = f.label(settings);
                            let b = if i == 0 { primary_button(ui, true, label) } else { ui.button(label) };
                            if b.clicked() {
                                pressed = Some(f.clone());
                            }
                        }
                    });
                }
                crate::feedback::report_button(ui, &m.title, &format!("{}: {}", m.title, m.text));
                if let Some(t) = &m.tech {
                    egui::CollapsingHeader::new(RichText::new("Technical details").size(theme::CAPTION).color(theme::MUTED()))
                        .id_salt(("chat_tech", m.id))
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(t).monospace().size(11.5).color(theme::MUTED())).wrap());
                        });
                }
                if let Some(d) = &m.details {
                    details_ui(ui, m.id, d, settings);
                }
            });
        }
    }
    pressed
}

/// The answer while it is being written: progress, the words so far, and Stop.
fn pending_bubble(ui: &mut Ui, label: &str, cloud: bool, stage: llm::Stage, shown: &str, secs: u64) -> bool {
    let mut stop = false;
    egui::Frame::new()
        .fill(CARD())
        .stroke(egui::Stroke::new(1.0_f32, VIOLET().gamma_multiply(0.6)))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::SPARKLE, VIOLET(), 26.0);
                ui.label(semi(label));
                pill(ui, None, if cloud { "Cloud" } else { "On this PC" }, if cloud { AMBER() } else { GREEN() });
                crate::theme::spinner_sized(ui, 14.0);
                let what = match stage {
                    llm::Stage::Collecting => "Looking at this PC…".to_owned(),
                    llm::Stage::SearchingFiles => "Searching your files…".to_owned(),
                    llm::Stage::Waiting if !cloud && secs >= 8 => {
                        format!("Loading the model… {secs} s (the first answer after a restart can take a minute)")
                    }
                    llm::Stage::Waiting => format!("Thinking… {secs} s"),
                    llm::Stage::Writing => format!("Writing… {secs} s"),
                };
                ui.label(caption(what));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button(format!("{}  Stop", icon::STOP))
                        .on_hover_text("Stop this answer. Anything already written is kept.")
                        .clicked()
                    {
                        stop = true;
                    }
                });
            });
            if !shown.trim().is_empty() {
                markdown(ui, shown);
            }
        });
    stop
}

/// Big buttons that start a conversation; first thing on an empty chat. Returns the question
/// (empty = "Find something in my files", which only fills the Ask box).
fn starter_grid(ui: &mut Ui, ready: bool, has_index: bool) -> Option<&'static str> {
    let mut picked = None;
    card(ui, |ui| {
        ui.label(theme::h2("What can I help with?"));
        ui.label(caption(if ready {
            "Pick one to start, or type your own question below. The app collects the right read-only data from this PC first."
        } else {
            "These work as soon as a model is ready (see above)."
        }));
        ui.add_space(4.0);
        let mut items: Vec<(&str, &str, &str, &'static str)> = STARTERS.to_vec();
        if has_index {
            items[5] = (icon::MAGNIFYING_GLASS, "Find something in my files", "Answers from the files you indexed in Know my PC", "");
        }
        let cols = 3;
        let gap = 10.0;
        let w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).max(160.0);
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (ic, title, sub, q) in row {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 62.0), egui::Sense::click());
                    let hover = resp.hovered() && ready;
                    ui.painter().rect(
                        rect,
                        egui::CornerRadius::same(10),
                        if hover { ACCENT().gamma_multiply(0.14) } else { theme::BG() },
                        egui::Stroke::new(1.0_f32, if hover { ACCENT() } else { BORDER() }),
                        egui::StrokeKind::Inside,
                    );
                    let p = rect.left_top() + egui::vec2(12.0, 11.0);
                    ui.painter().text(
                        p,
                        egui::Align2::LEFT_TOP,
                        *ic,
                        FontId::proportional(18.0),
                        if ready { ACCENT() } else { theme::MUTED() },
                    );
                    ui.painter().text(
                        p + egui::vec2(28.0, 0.0),
                        egui::Align2::LEFT_TOP,
                        *title,
                        FontId::new(theme::BODY, theme::semibold_family()),
                        TEXT(),
                    );
                    let sub = crate::safety::clip_text(sub, ((w - 44.0) / 6.2) as usize);
                    ui.painter().text(
                        p + egui::vec2(28.0, 22.0),
                        egui::Align2::LEFT_TOP,
                        sub,
                        FontId::proportional(theme::CAPTION),
                        theme::MUTED(),
                    );
                    let resp = if ready { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
                    if resp.clicked() && ready {
                        picked = Some(*q);
                    }
                }
            });
        }
    });
    picked
}

impl App {
    fn chat_starters(&mut self, ui: &mut Ui, ready: bool) -> Option<&'static str> {
        starter_grid(ui, ready, self.know.know.has_index())
    }
}

/// The fix-it card. Returns true when "Open the approval queue" was pressed.
fn fix_plan_ui(ui: &mut Ui, id: u64, p: &FixPlan, settings: &Settings) -> bool {
    let mut open = false;
    egui::Frame::new()
        .fill(CARD())
        .stroke(egui::Stroke::new(1.0_f32, AMBER().gamma_multiply(0.6)))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal_wrapped(|ui| {
                theme::icon_badge(ui, icon::WRENCH, AMBER(), 26.0);
                ui.label(semi("Suggested fixes"));
                pill(ui, None, if p.cloud { "Cloud" } else { "On this PC" }, if p.cloud { AMBER() } else { GREEN() });
                if p.demo {
                    pill(ui, Some(icon::SPARKLE), crate::agent_demo::LABEL, VIOLET());
                }
            });
            if p.unstructured {
                ui.add(egui::Label::new(caption("The model did not answer in the expected format, so its text is shown as is and nothing was queued.")).wrap());
            } else if !p.summary.is_empty() {
                pill(ui, None, &format!("Seriousness: {}", p.severity.label()), AMBER());
            }
            if !p.summary.is_empty() {
                markdown(ui, &p.summary);
            }
            if !p.reasoning.is_empty() {
                ui.label(RichText::new("Reasoning and manual steps").color(theme::MUTED()).size(12.5));
                for r in &p.reasoning {
                    ui.add(egui::Label::new(format!("•  {r}")).wrap());
                }
            }
            if p.proposals.is_empty() {
                ui.add(egui::Label::new(muted("No allowed action applies here, so nothing was queued. This app can only propose two things: lower a process's priority, or restart a service that is not protected. The steps above are for you to do yourself.")).wrap());
            } else {
                ui.label(RichText::new("Proposed actions").color(theme::MUTED()).size(12.5));
                for a in &p.proposals {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(icon::SHIELD_CHECK).color(AMBER()));
                        ui.label(semi(a.describe()));
                    });
                    if !a.reason.is_empty() {
                        ui.add(egui::Label::new(caption(format!("Why: {}", a.reason))).wrap());
                    }
                }
                if let Some(e) = &p.queue_error {
                    ui.add(egui::Label::new(RichText::new(format!("Could not save them to the approval queue: {e}")).color(RED())).wrap());
                } else {
                    let msg = if p.queued == 0 {
                        "Already in the approval queue, so nothing new was added. Nothing runs until you approve it there, and the app re-checks the target first.".to_owned()
                    } else {
                        format!("{} added to the approval queue. Nothing runs until you approve it there, and the app re-checks the target first.", p.queued)
                    };
                    ui.add(egui::Label::new(caption(msg)).wrap());
                    if ui.button(Fix::OpenApprovals.label(settings)).clicked() {
                        open = true;
                    }
                }
            }
            if !p.rejected.is_empty() {
                egui::CollapsingHeader::new(caption(format!("Ideas the app refused ({})", p.rejected.len()))).id_salt(("chat_rejected", id)).show(ui, |ui| {
                    for r in &p.rejected {
                        ui.add(egui::Label::new(caption(r)).wrap());
                    }
                });
            }
            let d = Details { tools: p.tools.clone(), prompt_text: p.prompt_text.clone(), cloud: p.cloud, redacted: p.redacted, provider: p.provider.clone(), model: p.model.clone() };
            details_ui(ui, id, &d, settings);
        });
    open
}

/// "What data was used": the collected data per tool and, one level deeper, the exact text sent.
fn details_ui(ui: &mut Ui, id: u64, d: &Details, _settings: &Settings) {
    egui::CollapsingHeader::new(
        RichText::new(format!("{}  Details: what data was used", icon::LIST_MAGNIFYING_GLASS)).size(12.5).color(theme::MUTED()),
    )
    .id_salt(("chat_details", id))
    .default_open(false)
    .show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            pill(ui, None, &format!("{} · {}", d.provider, d.model), VIOLET());
            pill(ui, None, if d.cloud { "Left this PC" } else { "Stayed on this PC" }, if d.cloud { AMBER() } else { GREEN() });
            pill(ui, None, if d.redacted { "Personal details hidden" } else { "Not redacted" }, if d.redacted { GREEN() } else { AMBER() });
        });
        for t in &d.tools {
            let head = if t.ok {
                format!("{}  {} · {} ms", icon::CHECK_CIRCLE, t.tool.label(), t.millis)
            } else {
                format!("{}  {} failed", icon::WARNING, t.tool.label())
            };
            egui::CollapsingHeader::new(RichText::new(head).color(if t.ok { TEXT() } else { AMBER() }))
                .id_salt(("chat_tool", id, t.tool.id()))
                .default_open(false)
                .show(ui, |ui| {
                    super::agents_page::code_box(ui, &format!("chat_tool_text_{id}_{}", t.tool.id()), &t.text, 220.0);
                });
        }
        egui::CollapsingHeader::new(RichText::new(format!("{}  Exact text sent to the model", icon::EYE)).color(theme::MUTED()))
            .id_salt(("chat_sent", id))
            .default_open(false)
            .show(ui, |ui| {
                super::agents_page::code_box(ui, &format!("chat_sent_text_{id}"), &d.prompt_text, 320.0);
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_markup() {
        let s = spans("Close **Chrome** tabs, then run `ollama pull x` now");
        assert_eq!(
            s,
            vec![
                ("Close ".to_owned(), Style::Plain),
                ("Chrome".to_owned(), Style::Bold),
                (" tabs, then run ".to_owned(), Style::Plain),
                ("ollama pull x".to_owned(), Style::Code),
                (" now".to_owned(), Style::Plain),
            ]
        );
        assert_eq!(spans("2 ** 3 and `unclosed"), vec![("2 ** 3 and `unclosed".to_owned(), Style::Plain)]);
        assert_eq!(spans("****"), vec![("****".to_owned(), Style::Plain)]);
        assert!(spans("").is_empty());
        let (m, r) = list_marker("  - item").unwrap();
        assert_eq!((m.as_str(), r), ("•", "item"));
        let (m, r) = list_marker("12. twelve").unwrap();
        assert_eq!((m.as_str(), r), ("12.", "twelve"));
        assert!(list_marker("2026 was a year").is_none());
    }

    #[test]
    fn problems_offer_fixes() {
        let s = Settings::default();
        let d = Detected {
            copilot: copilot::Status::Shim(r"C:\Users\k\AppData\Local\Programs\Microsoft VS Code\bin\copilot-shim\copilot.exe".into()),
            ollama: Ok(vec!["gemma4:latest".into()]),
            openai: Err("no API key saved".into()),
        };
        let (title, text, fixes) = problem_for(ProviderKind::Copilot, Some(&d), &s, "");
        assert!(title.contains("Copilot") && text.contains("winget install GitHub.Copilot"));
        assert_eq!(fixes[0], Fix::CopyInstall);
        assert!(fixes.iter().any(|f| matches!(f, Fix::UseModel(o) if o.model == "gemma4:latest")));
        assert!(fixes.contains(&Fix::OpenProviders));
    }

    #[test]
    fn local_errors_become_plain_problems_with_a_fix() {
        let s = Settings { default_provider: ProviderKind::Ollama, ..Settings::default() };
        let d = Detected { copilot: copilot::Status::NotFound, ollama: Ok(vec!["gemma4:latest".into()]), openai: Err("x".into()) };
        let (t, text, fixes, tech) =
            friendly_problem(ProviderKind::Ollama, Some(&d), &s, "could not connect to localhost. Is the server running on this PC?");
        assert_eq!(t, "Ollama isn't running");
        assert!(!text.contains("localhost"), "jargon stays under Technical details");
        assert_eq!(fixes[0], Fix::StartOllama);
        assert!(tech.unwrap().contains("localhost"));
        let (t, _, fixes, _) =
            friendly_problem(ProviderKind::Ollama, Some(&d), &s, "the Ollama model 'llama3.2' is not installed. Installed: gemma4:latest");
        assert!(t.contains("isn't downloaded"));
        assert_eq!(fixes[0], Fix::PullModel(crate::ai_setup::STARTER_MODEL.to_owned()));
        assert!(fixes.iter().any(|f| matches!(f, Fix::UseModel(o) if o.model == "gemma4:latest")));
        assert_eq!(local_trouble("localhost did not answer in time. Is the server running on this PC?"), LocalTrouble::TooSlow);
        assert_eq!(local_trouble("the model sent back an empty answer"), LocalTrouble::Empty);
        assert_eq!(local_trouble("HTTP 500: the server had an error"), LocalTrouble::Other);
        // cloud providers keep their own messages
        let (t, ..) = friendly_problem(ProviderKind::OpenAi, Some(&d), &s, "HTTP 401: the key or token was refused");
        assert_eq!(t, "The cloud model could not answer");
    }

    #[test]
    fn only_the_newest_problem_keeps_its_buttons() {
        let mut c = Chat::default();
        c.push(Role::Problem, "first", String::new()).fixes = vec![Fix::Retry];
        c.push(Role::User, "", "again".to_owned());
        c.push(Role::Problem, "second", String::new()).fixes = vec![Fix::Retry];
        assert!(c.msgs[0].stale && !c.msgs[2].stale);
    }

    #[test]
    fn pc_questions_skip_the_files_until_the_owner_decides() {
        assert!(!wants_files(true, false, true, "Why is my PC slow right now?"), "automatic: a PC question uses live data");
        assert!(wants_files(true, false, true, "When does my car insurance renew?"));
        assert!(wants_files(true, true, true, "Why is my PC slow right now?"), "the owner ticked the box");
        assert!(!wants_files(true, true, false, "anything"), "no index");
        assert!(!wants_files(false, true, true, "When does my car insurance renew?"));
    }

    #[test]
    fn every_starter_question_collects_pc_data() {
        for (_, title, _, q) in STARTERS {
            assert!(tools_for_question_opt(q).is_some(), "{title} should pick PC data by itself");
        }
    }

    #[test]
    fn file_passages_to_the_cloud_are_always_redacted() {
        assert!(redact_for_files(false, true, true));
        assert!(!redact_for_files(false, false, true), "local: the owner's own setting");
        assert!(!redact_for_files(false, true, false));
        assert!(redact_for_files(true, false, false));
    }

    #[test]
    fn follow_ups_get_history() {
        let mut c = Chat::default();
        c.push(Role::User, "", "why slow?".to_owned());
        c.push(Role::Answer { secs: 1.0, demo: false }, "", "Chrome uses 55% CPU.".to_owned());
        c.push(Role::User, "", "and memory?".to_owned());
        assert_eq!(c.history(true), vec![("why slow?".to_owned(), "Chrome uses 55% CPU.".to_owned())]);
        assert_eq!(c.last_question().as_deref(), Some("and memory?"));
    }

    #[test]
    fn answers_written_from_files_stay_out_of_cloud_follow_ups_and_fix_proposals() {
        let mut c = Chat::default();
        c.push(Role::User, "", "where is my tax return?".to_owned());
        let m = c.push(Role::Answer { secs: 1.0, demo: false }, "", "It is in [1].".to_owned());
        m.sources = vec![Hit {
            n: 1,
            path: r"C:\n\tax.md".into(),
            title: "tax.md".into(),
            kind: knowledge::DocKind::File,
            score: 0.9,
            text: "Tax return 2025 total income 91,000".into(),
            mtime: 1,
        }];
        c.push(Role::User, "", "why is the PC slow?".to_owned());
        c.push(Role::Answer { secs: 1.0, demo: false }, "", "Chrome uses 55% CPU.".to_owned());
        assert_eq!(c.history(false).len(), 2, "a local request may use every earlier answer");
        assert_eq!(
            c.history(true),
            vec![("why is the PC slow?".to_owned(), "Chrome uses 55% CPU.".to_owned())],
            "a cloud request without the files switch gets none that came from files"
        );
        assert!(answer_used_files(&c.msgs[1]) && !answer_used_files(&c.msgs[3]));
    }
}
