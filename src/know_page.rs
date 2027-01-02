//! The Know my PC page: choose folders and rules, build and watch the index, try a search, and
//! set the embedding model up. The work happens on the indexer thread (`know_ingest`); this file
//! shows state and turns clicks into commands.

#![forbid(unsafe_code)]
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Align, Layout, RichText, Ui};

use crate::icons as icon;
use crate::know_ingest::{self, KnowConfig};
use crate::knowledge::{Cmd, DocKind, Hit, Knowledge, RunState};
use crate::llm;
use crate::manage::Job;
use crate::theme::{
    self, caption, card, ink, muted, notice, page_header, pill, primary_button, semi, ACCENT, AMBER, GREEN, MUTED, RED, TEXT, VIOLET,
};
use crate::{App, Tab};

pub struct KnowUi {
    pub know: Knowledge,
    /// The saved settings (what the indexer runs with).
    pub cfg: KnowConfig,
    draft: KnowConfig,
    folder_in: String,
    include_t: String,
    exclude_t: String,
    ext_t: String,
    msg: Option<(bool, String)>,
    models: Job<Vec<String>>,
    pull: Job<String>,
    pull_started: Option<Instant>,
    pull_prog: Arc<Mutex<llm::PullProgress>>,
    adv_open: bool,
    picker: Job<String>,
    models_at: Option<Instant>,
    confirm_delete: bool,
    q: String,
    search: Job<Vec<Hit>>,
    searched: Option<String>,
}

impl KnowUi {
    pub fn new(ctx: &egui::Context) -> Self {
        let know = Knowledge::open(ctx);
        let cfg = if crate::llm::demo_mode() { demo_config() } else { KnowConfig::load() };
        let mut k = Self {
            know,
            draft: cfg.clone(),
            cfg,
            folder_in: String::new(),
            include_t: String::new(),
            exclude_t: String::new(),
            ext_t: String::new(),
            msg: None,
            models: Job::new(),
            pull: Job::new(),
            pull_started: None,
            pull_prog: Arc::default(),
            adv_open: false,
            picker: Job::new(),
            models_at: None,
            confirm_delete: false,
            q: String::new(),
            search: Job::new(),
            searched: None,
        };
        k.texts_from_draft();
        k
    }

    fn texts_from_draft(&mut self) {
        self.include_t = self.draft.include.join("\n");
        self.exclude_t = self.draft.exclude.join("\n");
        self.ext_t = self.draft.extensions.join(", ");
    }

    /// The draft with the text boxes turned back into lists, checked.
    fn draft_config(&self) -> Result<KnowConfig, String> {
        let mut c = self.draft.clone();
        let lines = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        c.include = lines(&self.include_t);
        c.exclude = lines(&self.exclude_t);
        c.extensions = self.ext_t.split([',', ' ', '\n', ';']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
        c.validated()
    }

    /// Saves the checked draft as the active settings.
    fn save(&mut self) -> Result<KnowConfig, String> {
        let c = self.draft_config()?;
        c.save()?;
        self.draft = c.clone();
        self.cfg = c.clone();
        self.texts_from_draft();
        Ok(c)
    }

    /// At start-up: re-scan quietly when the owner chose folders and automatic re-scans.
    pub fn start_auto(&self, ollama: &llm::OllamaCfg) {
        if self.cfg.auto_rescan && !self.cfg.folders.is_empty() && !crate::startup::safe_mode() {
            self.know.send(Cmd::Run(self.cfg.clone(), ollama.clone(), false));
        }
    }
}

/// Preview build only: a small made-up folder of documents, so the page and Chat have something.
fn demo_config() -> KnowConfig {
    let dir = std::env::temp_dir().join("wt-demo-docs");
    let files: [(&str, &str); 4] = [
        (
            "budget-2026.md",
            "# Household budget 2026\n\nRent is 1,850 per month and is due on the 1st. Groceries average 620 a month. The car insurance renews in March and costs 142 per month.\nWe want to save 400 per month for the trip to Lisbon in May.\n",
        ),
        (
            "gpu-training-notes.md",
            "# GPU training notes\n\nThe RTX 4070 Laptop GPU has 8 GB of video memory. LoRA fine-tuning of the 3B model fits at batch size 2 with 4-bit weights. Training runs overnight while the laptop is idle and plugged in.\nKeep the GPU under 80 C; the fans get loud above that.\n",
        ),
        (
            "tax-return-checklist.txt",
            "Tax return checklist\n- T4 slips from the employer arrive in February.\n- RRSP receipts are in the folder Documents/Taxes/2025.\n- The accountant needs the donation receipts by April 15.\n",
        ),
        (
            "procwell-ideas.md",
            "# Procwell ideas\n\nA Know my PC page that indexes my documents so Chat can answer with the file name. Later: build small apps on the same index.\nFine-tune only for style and tool use, never for facts.\n",
        ),
    ];
    let _ = std::fs::create_dir_all(&dir);
    for (n, t) in files {
        let _ = std::fs::write(dir.join(n), t);
    }
    KnowConfig { folders: vec![dir.to_string_lossy().into_owned()], ..KnowConfig::default() }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Good,
    Info,
    Warn,
    Bad,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StepState {
    Done,
    Active,
    Todo,
}

/// A numbered step card: a coloured number (a check mark when done), a title and the body.
fn step_card(ui: &mut Ui, n: u32, title: &str, state: StepState, body: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
            let (color, glyph) = match state {
                StepState::Done => (GREEN(), icon::CHECK.to_owned()),
                StepState::Active => (ACCENT(), n.to_string()),
                StepState::Todo => (MUTED(), n.to_string()),
            };
            ui.painter().circle_filled(rect.center(), 14.0, color.gamma_multiply(0.22));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::new(theme::BODY, theme::semibold_family()),
                color,
            );
            ui.label(theme::h2(title).color(TEXT()));
            if state == StepState::Done {
                pill(ui, None, "Done", GREEN());
            }
        });
        body(ui);
    });
}

/// 1234567 → "1,234,567".
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

struct FlowInput<'a> {
    loaded: bool,
    ollama_missing: bool,
    checking: bool,
    model_ok: Option<bool>,
    pulling: bool,
    folders: usize,
    include_system: bool,
    running: bool,
    state: &'a RunState,
    files: usize,
    system: usize,
    chunks: usize,
    done: usize,
    total: usize,
}

struct Flow {
    tone: Tone,
    headline: String,
    next: String,
}

/// The one sentence at the top: where the 1-2-3 flow stands and what to do next.
fn flow_status(i: &FlowInput) -> Flow {
    let f = |tone, h: String, n: &str| Flow { tone, headline: h, next: n.to_owned() };
    if let RunState::Failed(e) = i.state {
        return f(Tone::Bad, format!("Indexing stopped: {e}"), "Fix that, then press “Build the index” again.");
    }
    if i.running {
        let h = match i.state {
            RunState::Paused => "Indexing is paused.".to_owned(),
            RunState::WaitingIdle => "Waiting until you are away from the PC, then it starts.".to_owned(),
            _ if i.total > 0 => format!("Reading your files: {} of {}.", thousands(i.done), thousands(i.total)),
            _ => "Looking for your files…".to_owned(),
        };
        return f(Tone::Info, h, "");
    }
    if !i.loaded {
        return f(Tone::Info, "Loading the saved index…".to_owned(), "");
    }
    if i.ollama_missing {
        return f(Tone::Warn, "Know my PC needs Ollama, and it is not running.".to_owned(), "Step 1: install or start Ollama.");
    }
    if i.pulling {
        return f(Tone::Info, "Downloading the search model…".to_owned(), "");
    }
    if i.checking && i.model_ok.is_none() {
        return f(Tone::Info, "Checking Ollama…".to_owned(), "");
    }
    if i.model_ok == Some(false) {
        return f(Tone::Warn, "The search model is not installed yet.".to_owned(), "Step 1: press “Get the search model”.");
    }
    if i.folders == 0 && !i.include_system && i.files == 0 {
        return f(Tone::Info, "Choose what to search.".to_owned(), "Step 2: pick a folder, or turn on the PC facts.");
    }
    if i.files + i.system == 0 {
        return f(Tone::Info, "Ready to build your index.".to_owned(), "Step 3: press “Build the index”.");
    }
    f(
        Tone::Good,
        format!("Searched {} files and {} facts about this PC. Chat can now answer from them.", thousands(i.files), thousands(i.system)),
        if i.chunks > 0 { "Ask Chat a question, or try a search below." } else { "" },
    )
}

impl App {
    pub(crate) fn know_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 10.0;
        let ollama = self.agents.settings.ollama.clone();
        {
            let k = &mut self.know;
            k.pull.poll();
            k.search.poll();
            k.models.poll();
            if k.pull.data.is_some() && k.pull_started.is_some() {
                let r = k.pull.data.take();
                k.pull_started = None;
                k.msg = Some(match r {
                    Some(Ok(m)) => (true, m),
                    Some(Err(e)) => (false, e),
                    None => (false, "the download ended without a result".to_owned()),
                });
                k.models.data = None;
            }
            // Ollama not reachable: look again every few seconds, so installing or starting it is noticed.
            if k.models.err().is_some()
                && !k.models.loading()
                && k.models_at.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(4))
            {
                k.models.data = None;
            }
            if k.models.data.is_none() && !k.models.loading() {
                k.models_at = Some(Instant::now());
            }
            if k.models.err().is_some() {
                ctx.request_repaint_after(std::time::Duration::from_secs(2));
            }
            let o = ollama.clone();
            k.models.ensure(ctx, move || llm::ollama_models(&o));
        }
        let mut learn = false;
        page_header(
            ui,
            icon::LAPTOP,
            "Know my PC",
            "A private index of your files and system facts, so Chat can answer from them and name the file",
            |ui| {
                learn = crate::ai_learn::how_button(ui, "How this works");
            },
        );
        if learn {
            self.open_ai_learn(crate::ai_learn::AiSection::Know);
        }
        crate::agents_page::demo_banner(ui);

        let prog = self.know.know.progress();
        let stats = self.know.know.stats();
        let running = matches!(prog.state, RunState::Scanning | RunState::Indexing | RunState::Paused | RunState::WaitingIdle);
        let ollama_err = self.know.models.err().map(str::to_owned);
        let model_ok = self.know.models.ok().map(|m| llm::pick_installed(&self.know.draft.model, m).is_some());
        let pulling = self.know.pull.loading();
        let step1 = model_ok == Some(true);
        let step2 = !self.know.draft.folders.is_empty();
        let model_name = self.know.draft.model.clone();
        let mut index_now = false;
        let mut cmd: Option<Cmd> = None;
        let mut pull = false;
        let mut delete = false;
        let mut recheck = false;
        let mut pick = false;
        let mut remove: Option<usize> = None;
        let mut add: Option<String> = None;
        let mut save_now = false;

        // ---- one plain sentence about where things stand ------------------------------------
        let flow = flow_status(&FlowInput {
            loaded: self.know.know.loaded(),
            ollama_missing: ollama_err.is_some(),
            checking: self.know.models.data.is_none(),
            model_ok,
            pulling,
            folders: self.know.draft.folders.len(),
            include_system: self.know.draft.include_system,
            running,
            state: &prog.state,
            files: stats.files,
            system: stats.system,
            chunks: stats.chunks,
            done: prog.done,
            total: prog.total,
        });
        let tone = match flow.tone {
            Tone::Good => GREEN(),
            Tone::Info => ACCENT(),
            Tone::Warn => AMBER(),
            Tone::Bad => RED(),
        };
        notice(ui, tone, |ui| {
            ui.add(egui::Label::new(RichText::new(&flow.headline).size(15.5).family(theme::semibold_family()).color(TEXT())).wrap());
            if !flow.next.is_empty() {
                ui.add(egui::Label::new(RichText::new(format!("Next: {}", flow.next)).size(13.5).color(tone)).wrap());
            }
        });
        if let Some((ok, m)) = &self.know.msg {
            ui.add(egui::Label::new(RichText::new(m).color(if *ok { GREEN() } else { RED() })).wrap());
        }

        // ---- step 1: the search model ----------------------------------------------------------
        let st1 = if step1 { StepState::Done } else { StepState::Active };
        step_card(ui, 1, "Get the search model", st1, |ui| {
            ui.add(egui::Label::new(muted("A small model (about 270 MB) that turns text into numbers so Know my PC can search by meaning. It runs on this PC, through Ollama, and is separate from your chat model.")).wrap());
            if step1 {
                ui.label(
                    RichText::new(format!("{}  Ready: {model_name} is installed in Ollama", icon::CHECK_CIRCLE))
                        .color(GREEN())
                        .family(theme::semibold_family()),
                );
            } else if let Some(e) = &ollama_err {
                ui.label(
                    RichText::new(format!("{}  Ollama is not running on this PC", icon::WARNING))
                        .color(AMBER())
                        .family(theme::semibold_family()),
                );
                ui.add(
                    egui::Label::new(muted(
                        "Ollama is the free program that runs models locally. Install it, open it once, and this page notices by itself.",
                    ))
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, true, format!("{}  Get Ollama (ollama.com)", icon::ARROW_SQUARE_OUT)).clicked() {
                        self.status = match crate::cmd::open_uri("https://ollama.com/download") {
                            Ok(()) => "Opened the Ollama download page".to_owned(),
                            Err(e) => e,
                        };
                    }
                    if ui.button(format!("{}  Copy: winget install Ollama.Ollama", icon::COPY)).clicked() {
                        ctx.copy_text("winget install Ollama.Ollama".to_owned());
                        self.status = "Copied: winget install Ollama.Ollama — paste it into Terminal".to_owned();
                    }
                    if ui.button(format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                        recheck = true;
                    }
                });
                ui.add(egui::Label::new(caption(format!("Checking every few seconds. ({})", crate::safety::clip_text(e, 90)))).wrap());
            } else if self.know.models.data.is_none() {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(muted("Checking Ollama…"));
                });
            } else if pulling {
                let p = self.know.pull_prog.lock().map(|g| g.clone()).unwrap_or_default();
                let secs = self.know.pull_started.map_or(0, |t| t.elapsed().as_secs());
                let frac = p.fraction().unwrap_or(0.0);
                let text = match p.fraction() {
                    Some(f) => {
                        format!("Downloading {model_name}: {:.0}% ({} of {} MB)", f * 100.0, p.completed / 1_000_000, p.total / 1_000_000)
                    }
                    None => format!("Starting the download… {secs} s"),
                };
                ui.add(egui::ProgressBar::new(frac).text(RichText::new(text).color(theme::ON_ACCENT())));
                ui.label(caption(format!(
                    "{} · this can take a few minutes; you can leave this page.",
                    if p.status.is_empty() { "connecting" } else { &p.status }
                )));
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            } else {
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, true, format!("{}  Get the search model", icon::DOWNLOAD_SIMPLE))
                        .on_hover_text(
                            "Asks your local Ollama to download this model (the same as: ollama pull). Nothing else is installed.",
                        )
                        .clicked()
                    {
                        pull = true;
                    }
                    if self.know.msg.as_ref().is_some_and(|m| !m.0) {
                        ui.label(RichText::new("The last attempt failed; press the button to try again.").color(AMBER()));
                    }
                });
            }
        });

        // ---- step 2: folders ---------------------------------------------------------------------
        let st2 = if step2 {
            StepState::Done
        } else if step1 {
            StepState::Active
        } else {
            StepState::Todo
        };
        step_card(ui, 2, "Choose folders", st2, |ui| {
            ui.add(egui::Label::new(muted("Pick the folders whose documents you want to ask about. Files stay where they are; the index keeps a searchable copy of their text on this PC only.")).wrap());
            ui.horizontal_wrapped(|ui| {
                let busy = self.know.picker.loading();
                if primary_button(ui, !busy, format!("{}  Choose a folder…", icon::FOLDER_OPEN)).clicked() {
                    pick = true;
                }
                if busy {
                    crate::theme::spinner(ui);
                }
                let sug = know_ingest::suggested_folders();
                for s in sug.iter().filter(|s| !self.know.draft.folders.iter().any(|f| f.eq_ignore_ascii_case(s))) {
                    let name = s.rsplit(['\\', '/']).next().unwrap_or(s);
                    if ui.button(format!("{}  {name}", icon::PLUS)).on_hover_text(s).clicked() {
                        add = Some(s.clone());
                    }
                }
            });
            if self.know.draft.folders.is_empty() {
                ui.label(caption("No folders yet. Click “Choose a folder…”, or add Documents or Desktop with one click."));
            }
            for (i, f) in self.know.draft.folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::FOLDER).color(ACCENT()));
                    let name = f.rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(f);
                    ui.label(semi(name).color(TEXT()));
                    ui.add(egui::Label::new(caption(f)).truncate());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button(format!("{}  Remove", icon::X)).clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
        });

        // ---- step 3: build ----------------------------------------------------------------------------
        let st3 = if matches!(prog.state, RunState::Done) && self.know.know.has_index() {
            StepState::Done
        } else if step1 && step2 {
            StepState::Active
        } else {
            StepState::Todo
        };
        step_card(ui, 3, "Build the index", st3, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::STACK, VIOLET(), 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.know.know.loaded() && (stats.files + stats.system) > 0 {
                        ui.label(
                            semi(format!("Searched {} files and {} facts about this PC", thousands(stats.files), thousands(stats.system)))
                                .color(TEXT()),
                        );
                        ui.label(caption(format!(
                            "{} passages in the index. Chat can now answer from them and name the file.",
                            thousands(stats.chunks)
                        )));
                    } else {
                        ui.label(semi("Nothing indexed yet").color(TEXT()));
                    }
                    if let Some(ts) = prog.last_finished {
                        ui.label(caption(format!("last updated {}", crate::cmd::local_stamp(ts))));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if running {
                        if ui.button(format!("{}  Stop", icon::STOP)).clicked() {
                            cmd = Some(Cmd::Stop);
                        }
                        if prog.state == RunState::Paused {
                            if ui.button(format!("{}  Resume", icon::PLAY)).clicked() {
                                cmd = Some(Cmd::Resume);
                            }
                        } else if ui.button(format!("{}  Pause", icon::PAUSE)).clicked() {
                            cmd = Some(Cmd::Pause);
                        }
                    } else {
                        let ready = step1 && (step2 || self.know.draft.include_system);
                        let label = if self.know.know.has_index() { "Update the index" } else { "Build the index" };
                        if primary_button(ui, ready, format!("{}  {label}", icon::ARROW_CLOCKWISE))
                            .on_hover_text("Reads the chosen folders, then adds new and changed files. Unchanged files are skipped.")
                            .clicked()
                        {
                            index_now = true;
                        }
                    }
                });
            });
            if !running && !(step1 && (step2 || self.know.draft.include_system)) {
                ui.label(
                    RichText::new(if !step1 {
                        "Finish step 1 first: the search model is needed to build the index."
                    } else {
                        "Choose a folder in step 2, or turn on the PC facts below."
                    })
                    .size(12.5)
                    .color(AMBER()),
                );
            }
            if running {
                let frac = if prog.total > 0 { prog.done as f32 / prog.total as f32 } else { 0.0 };
                ui.add(
                    egui::ProgressBar::new(frac).text(
                        RichText::new(format!(
                            "{} of {} files{}",
                            prog.done,
                            prog.total,
                            if prog.current.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", crate::safety::clip_text(&prog.current, 60))
                            }
                        ))
                        .color(theme::ON_ACCENT()),
                    ),
                );
                ui.label(caption("Runs at low priority. Pausing keeps what is done so far."));
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
            if !prog.message.is_empty() {
                ui.add(egui::Label::new(RichText::new(&prog.message).color(AMBER())).wrap());
            }
            if let RunState::Failed(e) = &prog.state {
                ui.add(egui::Label::new(RichText::new(format!("{}  {e}", icon::WARNING)).color(RED())).wrap());
            }
            let d = &mut self.know.draft;
            let mut changed = false;
            changed |= ui
                .checkbox(
                    &mut d.include_system,
                    ink("Also include facts about this PC (hardware and GPU, installed apps, services, startup items)"),
                )
                .changed();
            changed |= ui
                .checkbox(
                    &mut d.auto_rescan,
                    ink(format!("Keep it up to date automatically (checks for changed files every {} min)", d.rescan_minutes)),
                )
                .changed();
            if changed {
                save_now = true;
            }
            if prog.state == RunState::Done || prog.unchanged + prog.chunks_added + prog.removed > 0 {
                ui.label(caption(format!(
                    "Last run: {} passages added, {} files unchanged, {} removed{}",
                    prog.chunks_added,
                    prog.unchanged,
                    prog.removed,
                    if prog.scrubbed > 0 {
                        format!(", {} password/token values blanked before indexing", prog.scrubbed)
                    } else {
                        String::new()
                    }
                )));
            }
            if !prog.skipped.is_empty() {
                let total: usize = prog.skipped.iter().map(|s| s.1).sum();
                egui::CollapsingHeader::new(RichText::new(format!("{total} items left out, and why")).size(13.0).color(TEXT()))
                    .id_salt("know_skipped")
                    .show(ui, |ui| {
                        for (why, n) in &prog.skipped {
                            ui.label(caption(format!("{n} × {why}")));
                        }
                    });
            }
        });

        // ---- advanced -----------------------------------------------------------------------------------
        let mut save = false;
        card(ui, |ui| {
            theme::disclosure(ui, &mut self.know.adv_open, &format!("{}  Advanced", icon::FUNNEL));
            if !self.know.adv_open {
                ui.label(caption(
                    "File types, include and exclude patterns, biggest file, the embedding model name, and typing a folder path.",
                ));
                return;
            }
            let d = &mut self.know.draft;
            egui::Grid::new("know_rules_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label(muted("File types"));
                ui.add(egui::TextEdit::multiline(&mut self.know.ext_t).desired_rows(2).desired_width(520.0).hint_text("txt, md, docx ..."));
                ui.end_row();
                ui.label(muted("Only these"));
                ui.add(
                    egui::TextEdit::multiline(&mut self.know.include_t)
                        .desired_rows(2)
                        .desired_width(520.0)
                        .hint_text("optional, one per line: *.md   or   projects/**"),
                );
                ui.end_row();
                ui.label(muted("Also leave out"));
                ui.add(
                    egui::TextEdit::multiline(&mut self.know.exclude_t)
                        .desired_rows(2)
                        .desired_width(520.0)
                        .hint_text("optional, one per line: *.log   or   archive/**"),
                );
                ui.end_row();
                ui.label(muted("Biggest file"));
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut d.max_mb).range(1..=50).suffix(" MB"));
                    ui.label(caption("bigger files are skipped"));
                });
                ui.end_row();
                ui.label(muted("When"));
                ui.vertical(|ui| {
                    ui.checkbox(&mut d.only_idle, ink("Only while I am away (no keyboard or mouse for 2 minutes)"));
                    ui.horizontal(|ui| {
                        ui.label(muted("Look for changed files every"));
                        ui.add(egui::DragValue::new(&mut d.rescan_minutes).range(5..=1440).suffix(" min"));
                    });
                });
                ui.end_row();
                ui.label(muted("Embedding model"));
                ui.add(egui::TextEdit::singleline(&mut d.model).desired_width(240.0));
                ui.end_row();
                ui.label(muted("Add a folder by path"));
                ui.horizontal(|ui| {
                    let r =
                        ui.add(egui::TextEdit::singleline(&mut self.know.folder_in).hint_text("a full folder path").desired_width(380.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button(format!("{}  Add", icon::PLUS)).clicked() || enter) && !self.know.folder_in.trim().is_empty() {
                        add = Some(self.know.folder_in.trim().to_owned());
                    }
                });
                ui.end_row();
            });
            ui.add(
                egui::Label::new(caption(
                    "Always left out, whatever you choose: .env, *.pem, *.key, *.pfx, id_rsa*, anything named like a password, secret or credential, .ssh, browser profiles, AppData, password databases, node_modules, .git and build folders. Files that contain a private key are skipped, and values after password / token / key / secret are blanked before indexing. This is best effort: do not point it at folders with secrets you cannot afford to leak.",
                ))
                .wrap(),
            );
            if ui.button("Save advanced settings").clicked() {
                save = true;
            }
        });

        // ---- apply what was clicked ---------------------------------------------------------------------------
        if recheck {
            self.know.models.data = None;
        }
        if pick {
            self.know.picker.start(ctx, || crate::pick::pick_folder("Choose a folder to search").and_then(|p| p.ok_or_else(String::new)));
        }
        self.know.picker.poll();
        if let Some(r) = self.know.picker.data.take() {
            match r {
                Ok(p) => add = Some(p),
                Err(e) if e.is_empty() => {} // cancelled
                Err(e) => self.know.msg = Some((false, e)),
            }
        }
        if let Some(i) = remove {
            self.know.draft.folders.remove(i);
            self.know.msg = None;
            save_now = true;
        }
        if let Some(f) = add {
            match know_ingest::valid_folder(&f) {
                Ok(p) => {
                    if !self.know.draft.folders.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        self.know.draft.folders.push(p);
                        save_now = true;
                    }
                    self.know.folder_in.clear();
                    self.know.msg = None;
                }
                Err(e) => self.know.msg = Some((false, e)),
            }
        }
        if save || index_now || save_now {
            match self.know.save() {
                Ok(c) => {
                    if index_now {
                        self.know.know.send(Cmd::Run(c, ollama.clone(), true));
                        self.know.msg = None;
                    } else if save {
                        self.know.msg = Some((true, "Saved.".to_owned()));
                    }
                }
                Err(e) => self.know.msg = Some((false, e)),
            }
        }
        if let Some(c) = cmd {
            self.know.know.send(c);
        }
        if pull {
            let m = self.know.draft.model.clone();
            let o = ollama.clone();
            let prog_shared = Arc::clone(&self.know.pull_prog);
            self.know.pull_started = Some(Instant::now());
            self.know.msg = None;
            self.know.pull.start(ctx, move || llm::ollama_pull_stream(&o, &m, &prog_shared));
        }

        // ---- try a search -----------------------------------------------------------------
        let mut open: Option<(String, bool)> = None;
        let mut goto: Option<Tab> = None;
        card(ui, |ui| {
            ui.label(theme::h2("Try a search"));
            ui.add(egui::Label::new(caption("Shows what Chat would be given for a question: the best-matching passages and the file each came from. Nothing is sent anywhere.")).wrap());
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.know.q)
                        .hint_text("for example: when is the car insurance renewed?")
                        .desired_width(480.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let can = self.know.know.has_index() && !self.know.search.loading() && !self.know.q.trim().is_empty();
                if (primary_button(ui, can, format!("{}  Search", icon::MAGNIFYING_GLASS)).clicked() || (enter && can)) && can {
                    let know = self.know.know.clone();
                    let (q, o) = (self.know.q.trim().to_owned(), ollama.clone());
                    self.know.searched = Some(q.clone());
                    self.know.search.data = None;
                    self.know.search.start(ctx, move || know.search(&o, &q, 6));
                }
            });
            if self.know.search.loading() {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(caption("Searching…"));
                });
            }
            match &self.know.search.data {
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(RED()));
                }
                Some(Ok(hits)) if hits.is_empty() => {
                    crate::graphics::state_block(ui, "empty-search", "No matches", "Nothing in the index matches that closely enough.");
                }
                Some(Ok(hits)) => {
                    for h in hits {
                        hit_row(ui, h, &mut open, &mut goto);
                    }
                }
                None => {}
            }
        });
        if let Some((p, reveal)) = open {
            self.open_source(&p, reveal);
        }
        if let Some(t) = goto {
            self.tab = t;
        }

        // ---- delete -----------------------------------------------------------------------
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::h2("Delete the index"));
                ui.label(caption(format!(
                    "Removes the saved index ({}). Your files are never touched.",
                    know_index_path_label(&self.know.know)
                )));
            });
            if self.know.confirm_delete {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Delete the whole index? You can build it again.").color(AMBER()));
                    if ui.button(RichText::new("Yes, delete it").color(RED())).clicked() {
                        delete = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.know.confirm_delete = false;
                    }
                });
            } else if ui
                .add_enabled(self.know.know.has_index() || running, egui::Button::new(format!("{}  Delete index", icon::TRASH)))
                .clicked()
            {
                self.know.confirm_delete = true;
            }
        });
        if delete {
            self.know.know.send(Cmd::DeleteAll);
            self.know.confirm_delete = false;
            self.know.msg = Some((true, "The index was deleted.".to_owned()));
        }
        ui.add_space(10.0);
        let _ = TEXT;
    }

    /// Opens (or shows the folder of) a file that is in the index. Only indexed paths, and only
    /// file types that cannot run code, are ever opened.
    pub(crate) fn open_source(&mut self, path: &str, reveal: bool) {
        if !self.know.know.is_indexed(path) {
            self.status = "That file is not in the index, so it was not opened.".to_owned();
            return;
        }
        self.status = match crate::cmd::open_indexed_file(path, reveal) {
            Ok(()) => {
                if reveal {
                    "Opened the folder".to_owned()
                } else {
                    "Opened the file".to_owned()
                }
            }
            Err(e) => e,
        };
    }
}

fn know_index_path_label(k: &Knowledge) -> String {
    k.dir.join("index.bin").display().to_string()
}

/// One search hit with Open / Show folder buttons (or a link to the Procwell page for a
/// system document).
pub fn hit_row(ui: &mut Ui, h: &Hit, open: &mut Option<(String, bool)>, goto: &mut Option<Tab>) {
    ui.horizontal_wrapped(|ui| {
        pill(ui, None, &format!("[{}]", h.n), VIOLET());
        ui.label(semi(&h.title));
        ui.label(caption(match_label(h.score))).on_hover_text(format!("Similarity score {:.2}", h.score));
    });
    ui.horizontal_wrapped(|ui| match h.kind {
        DocKind::File => {
            ui.label(RichText::new(crate::safety::clip_text(&h.path, 120)).monospace().size(11.5).color(MUTED()));
            if crate::cmd::can_open_file(&h.path) && ui.small_button(format!("{}  Open", icon::ARROW_SQUARE_OUT)).clicked() {
                *open = Some((h.path.clone(), false));
            }
            if ui.small_button(format!("{}  Show folder", icon::FOLDER_OPEN)).clicked() {
                *open = Some((h.path.clone(), true));
            }
        }
        DocKind::System => {
            ui.label(caption("System facts collected by Procwell"));
            if let Some(t) = system_tab(&h.path) {
                if ui.small_button(format!("{}  Open that page", icon::ARROW_RIGHT)).clicked() {
                    *goto = Some(t);
                }
            }
        }
    });
    ui.add(egui::Label::new(caption(snippet(&h.text, 260))).wrap());
    ui.add_space(4.0);
}

pub fn system_tab(path: &str) -> Option<Tab> {
    Some(match path {
        "system://overview" => Tab::System,
        "system://hardware" => Tab::Inventory,
        "system://software" => Tab::Software,
        "system://services" => Tab::Services,
        "system://startup" => Tab::Tasks,
        _ => return None,
    })
}

fn snippet(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped = crate::safety::clip_text(&flat, max);
    if flat.chars().count() > max {
        format!("{clipped}…")
    } else {
        clipped
    }
}

impl App {
    /// Preview screenshots: wait until the demo index exists (and, for the page, a search ran).
    pub(crate) fn know_shot_ready(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let done = self.know.know.has_index() && matches!(self.know.know.progress().state, RunState::Done);
        match name {
            "know-chat" | "know-cloud" => done,
            "know-my-pc" => {
                if done && self.know.searched.is_none() {
                    let know = self.know.know.clone();
                    let o = self.agents.settings.ollama.clone();
                    let q = "when does the car insurance renew?".to_owned();
                    self.know.q.clone_from(&q);
                    self.know.searched = Some(q.clone());
                    self.know.search.start(ctx, move || know.search(&o, &q, 6));
                }
                done && self.know.search.data.is_some()
            }
            _ => true,
        }
    }
}

/// How well a passage matches the question, in words (the raw similarity score is on hover).
pub fn match_label(score: f32) -> &'static str {
    if score >= 0.5 {
        "strong match"
    } else if score >= 0.3 {
        "good match"
    } else {
        "weak match"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(state: &RunState) -> FlowInput<'_> {
        FlowInput {
            loaded: true,
            ollama_missing: false,
            checking: false,
            model_ok: Some(true),
            pulling: false,
            folders: 0,
            include_system: true,
            running: false,
            state,
            files: 0,
            system: 0,
            chunks: 0,
            done: 0,
            total: 0,
        }
    }

    #[test]
    fn numbers_get_thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_234), "1,234");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn the_status_sentence_walks_through_the_three_steps() {
        let idle = RunState::Idle;
        let mut i = input(&idle);
        i.ollama_missing = true;
        i.model_ok = None;
        let f = flow_status(&i);
        assert_eq!(f.tone, Tone::Warn);
        assert!(f.headline.contains("Ollama") && f.next.starts_with("Step 1"));
        let mut i = input(&idle);
        i.model_ok = Some(false);
        assert!(flow_status(&i).next.contains("Get the search model"));
        let mut i = input(&idle);
        i.include_system = false;
        assert!(flow_status(&i).next.starts_with("Step 2"));
        let i = input(&idle);
        assert!(flow_status(&i).next.starts_with("Step 3"));
        let mut i = input(&idle);
        i.files = 1234;
        i.system = 12;
        i.chunks = 9000;
        let f = flow_status(&i);
        assert_eq!(f.tone, Tone::Good);
        assert!(f.headline.contains("Searched 1,234 files") && f.headline.contains("Chat can now answer"), "{}", f.headline);
    }

    #[test]
    fn running_and_failed_runs_are_plain() {
        let scanning = RunState::Indexing;
        let mut i = input(&scanning);
        i.running = true;
        i.done = 120;
        i.total = 560;
        assert!(flow_status(&i).headline.contains("120 of 560"));
        let failed = RunState::Failed("the folder was not found".to_owned());
        let f = flow_status(&input(&failed));
        assert_eq!(f.tone, Tone::Bad);
        assert!(f.headline.contains("not found"));
    }
}
