//! The Know my PC page: choose folders and rules, build and watch the index, try a search, and
//! set the embedding model up. The work happens on the indexer thread (`know_ingest`); this file
//! shows state and turns clicks into commands.

#![forbid(unsafe_code)]
use std::time::Instant;

use eframe::egui::{self, Align, Layout, RichText, Ui};

use crate::icons as icon;
use crate::know_ingest::{self, KnowConfig};
use crate::knowledge::{Cmd, DocKind, Hit, Knowledge, RunState};
use crate::llm;
use crate::manage::Job;
use crate::theme::{self, caption, card, muted, notice, page_header, pill, primary_button, semi, AMBER, GREEN, MUTED, RED, TEXT, VIOLET};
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
        if self.cfg.auto_rescan && !self.cfg.folders.is_empty() {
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
            "windows-toolbox-ideas.md",
            "# Windows Toolbox ideas\n\nA Know my PC page that indexes my documents so Chat can answer with the file name. Later: build small apps on the same index.\nFine-tune only for style and tool use, never for facts.\n",
        ),
    ];
    let _ = std::fs::create_dir_all(&dir);
    for (n, t) in files {
        let _ = std::fs::write(dir.join(n), t);
    }
    KnowConfig { folders: vec![dir.to_string_lossy().into_owned()], ..KnowConfig::default() }
}

fn state_text(s: &RunState) -> (String, egui::Color32) {
    match s {
        RunState::Idle => ("Idle".to_owned(), MUTED),
        RunState::WaitingIdle => ("Waiting until you are away".to_owned(), AMBER),
        RunState::Scanning => ("Looking for files".to_owned(), VIOLET),
        RunState::Indexing => ("Indexing".to_owned(), VIOLET),
        RunState::Paused => ("Paused".to_owned(), AMBER),
        RunState::Done => ("Up to date".to_owned(), GREEN),
        RunState::NeedModel(_) => ("Needs the embedding model".to_owned(), AMBER),
        RunState::Failed(_) => ("Stopped with a problem".to_owned(), RED),
    }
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
        let model_ok = self.know.models.ok().map(|m| llm::pick_installed(&self.know.draft.model, m).is_some());
        let mut index_now = false;
        let mut cmd: Option<Cmd> = None;
        let mut pull = false;
        let mut delete = false;

        // ---- status -----------------------------------------------------------------------
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::STACK, VIOLET, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.know.know.loaded() {
                        ui.label(semi(format!(
                            "{} passages from {} files and {} system documents",
                            stats.chunks, stats.files, stats.system
                        )));
                    } else {
                        ui.label(semi("Loading the saved index…"));
                    }
                    let (t, c) = state_text(&prog.state);
                    ui.horizontal(|ui| {
                        pill(ui, None, &t, c);
                        if let Some(ts) = prog.last_finished {
                            ui.label(caption(format!("last finished {}", crate::cmd::local_stamp(ts))));
                        }
                    });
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
                        let ready = !self.know.draft.folders.is_empty() || self.know.draft.include_system;
                        if primary_button(ui, ready, format!("{}  Index now", icon::ARROW_CLOCKWISE))
                            .on_hover_text("Reads the chosen folders, then adds new and changed files. Unchanged files are skipped.")
                            .clicked()
                        {
                            index_now = true;
                        }
                    }
                });
            });
            if running {
                let frac = if prog.total > 0 { prog.done as f32 / prog.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).text(format!(
                    "{} of {} changed files{}",
                    prog.done,
                    prog.total,
                    if prog.current.is_empty() { String::new() } else { format!(" · {}", prog.current) }
                )));
                ui.label(caption("The indexer runs at below-normal priority. Pausing keeps what is done so far."));
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
            if !prog.message.is_empty() {
                ui.add(egui::Label::new(RichText::new(&prog.message).color(AMBER)).wrap());
            }
            if let RunState::Failed(e) = &prog.state {
                ui.add(egui::Label::new(RichText::new(format!("{}  {e}", icon::WARNING)).color(RED)).wrap());
            }
            if prog.state == RunState::Done || prog.unchanged + prog.chunks_added + prog.removed > 0 {
                ui.label(caption(format!(
                    "This run: {} passages added, {} files unchanged, {} removed{}",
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
                egui::CollapsingHeader::new(RichText::new(format!("{total} items left out, and why")).size(12.5).color(MUTED))
                    .id_salt("know_skipped")
                    .show(ui, |ui| {
                        for (why, n) in &prog.skipped {
                            ui.label(caption(format!("{n} × {why}")));
                        }
                    });
            }
        });

        // ---- embedding model --------------------------------------------------------------
        let need_model = matches!(prog.state, RunState::NeedModel(_)) || model_ok == Some(false);
        if need_model {
            let model = self.know.draft.model.clone();
            let pulling = self.know.pull.loading();
            notice(ui, AMBER, |ui| {
                ui.label(
                    RichText::new(format!("{}  The embedding model “{model}” is not installed in Ollama", icon::WARNING))
                        .color(AMBER)
                        .family(theme::semibold_family()),
                );
                ui.add(egui::Label::new(muted("An embedding model turns text into numbers so the index can search by meaning. It is small (about 270 MB for nomic-embed-text), runs on this PC, and is separate from the chat model. Nothing is indexed until it is installed.")).wrap());
                ui.horizontal_wrapped(|ui| {
                    if pulling {
                        ui.spinner();
                        let secs = self.know.pull_started.map_or(0, |t| t.elapsed().as_secs());
                        ui.label(semi(format!("Downloading… {secs} s")));
                        ui.label(caption("Ollama is downloading it; this can take a few minutes."));
                    } else {
                        if primary_button(ui, true, format!("{}  Download {model}", icon::ARROW_SQUARE_OUT))
                            .on_hover_text(
                                "Asks your local Ollama to download this model (its own pull request). Nothing else is installed.",
                            )
                            .clicked()
                        {
                            pull = true;
                        }
                        if ui.button(format!("{}  Copy: ollama pull {model}", icon::FILE_TEXT)).clicked() {
                            ctx.copy_text(format!("ollama pull {model}"));
                            self.status = format!("Copied: ollama pull {model} — paste it into Terminal");
                        }
                    }
                });
            });
            if pulling {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        if let Some((ok, m)) = &self.know.msg {
            ui.label(RichText::new(m).color(if *ok { GREEN } else { RED }));
        }

        // ---- folders ----------------------------------------------------------------------
        let mut remove: Option<usize> = None;
        let mut add: Option<String> = None;
        card(ui, |ui| {
            ui.label(theme::h2("Folders to index"));
            ui.add(egui::Label::new(caption("Nothing is read until you add a folder. Files stay where they are; the index keeps a searchable copy of their text on this PC only.")).wrap());
            if self.know.draft.folders.is_empty() {
                ui.label(muted("No folders chosen yet."));
            }
            for (i, f) in self.know.draft.folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::FOLDER).color(MUTED));
                    ui.label(RichText::new(f).monospace());
                    if ui.small_button(format!("{}  Remove", icon::X)).clicked() {
                        remove = Some(i);
                    }
                });
            }
            ui.horizontal(|ui| {
                let r = ui
                    .add(egui::TextEdit::singleline(&mut self.know.folder_in).hint_text("C:\\Users\\you\\Documents").desired_width(380.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button(format!("{}  Add folder", icon::PLUS)).clicked() || enter) && !self.know.folder_in.trim().is_empty() {
                    add = Some(self.know.folder_in.trim().to_owned());
                }
            });
            let sug = know_ingest::suggested_folders();
            if !sug.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(caption("Suggested:"));
                    for s in sug.iter().filter(|s| !self.know.draft.folders.iter().any(|f| f.eq_ignore_ascii_case(s))) {
                        if ui.small_button(s.rsplit(['\\', '/']).next().unwrap_or(s)).on_hover_text(s).clicked() {
                            add = Some(s.clone());
                        }
                    }
                });
            }
        });
        if let Some(i) = remove {
            self.know.draft.folders.remove(i);
            self.know.msg = None;
        }
        if let Some(f) = add {
            match know_ingest::valid_folder(&f) {
                Ok(p) => {
                    if !self.know.draft.folders.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        self.know.draft.folders.push(p);
                    }
                    self.know.folder_in.clear();
                    self.know.msg = None;
                }
                Err(e) => self.know.msg = Some((false, e)),
            }
        }

        // ---- rules ------------------------------------------------------------------------
        let mut save = false;
        card(ui, |ui| {
            egui::CollapsingHeader::new(RichText::new(format!("{}  Rules", icon::FUNNEL)).family(theme::semibold_family()).size(15.0)).id_salt("know_rules").default_open(true).show(ui, |ui| {
                let d = &mut self.know.draft;
                egui::Grid::new("know_rules_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    ui.label(muted("File types"));
                    ui.add(egui::TextEdit::multiline(&mut self.know.ext_t).desired_rows(2).desired_width(520.0).hint_text("txt, md, docx ..."));
                    ui.end_row();
                    ui.label(muted("Only these"));
                    ui.add(egui::TextEdit::multiline(&mut self.know.include_t).desired_rows(2).desired_width(520.0).hint_text("optional, one per line: *.md   or   projects/**"));
                    ui.end_row();
                    ui.label(muted("Also leave out"));
                    ui.add(egui::TextEdit::multiline(&mut self.know.exclude_t).desired_rows(2).desired_width(520.0).hint_text("optional, one per line: *.log   or   archive/**"));
                    ui.end_row();
                    ui.label(muted("Biggest file"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut d.max_mb).range(1..=50).suffix(" MB"));
                        ui.label(caption("bigger files are skipped"));
                    });
                    ui.end_row();
                    ui.label(muted("System facts"));
                    ui.checkbox(&mut d.include_system, "Also index this PC's hardware (incl. GPU), installed software, services and startup items");
                    ui.end_row();
                    ui.label(muted("When"));
                    ui.vertical(|ui| {
                        ui.checkbox(&mut d.only_idle, "Only while I am away (no keyboard or mouse for 2 minutes)");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut d.auto_rescan, "Look for changed files every");
                            ui.add_enabled(d.auto_rescan, egui::DragValue::new(&mut d.rescan_minutes).range(5..=1440).suffix(" min"));
                        });
                    });
                    ui.end_row();
                    ui.label(muted("Embedding model"));
                    ui.add(egui::TextEdit::singleline(&mut d.model).desired_width(240.0));
                    ui.end_row();
                });
                ui.add(
                    egui::Label::new(caption(
                        "Always left out, whatever you choose: .env, *.pem, *.key, *.pfx, id_rsa*, anything named like a password, secret or credential, .ssh, browser profiles, AppData, password databases, node_modules, .git and build folders. Files that contain a private key are skipped, and values after password / token / key / secret are blanked before indexing. This is best effort: do not point it at folders with secrets you cannot afford to leak.",
                    ))
                    .wrap(),
                );
                if ui.button("Save settings").clicked() {
                    save = true;
                }
            });
        });
        if save || index_now {
            match self.know.save() {
                Ok(c) => {
                    if index_now {
                        self.know.know.send(Cmd::Run(c, ollama.clone(), true));
                        self.know.msg = None;
                    } else {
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
            self.know.pull_started = Some(Instant::now());
            self.know.pull.start(ctx, move || llm::ollama_pull(&o, &m));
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
                    ui.spinner();
                    ui.label(caption("Searching…"));
                });
            }
            match &self.know.search.data {
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(RED));
                }
                Some(Ok(hits)) if hits.is_empty() => {
                    ui.label(muted("Nothing in the index matches that closely enough."));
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
                    ui.label(RichText::new("Delete the whole index? You can build it again.").color(AMBER));
                    if ui.button(RichText::new("Yes, delete it").color(RED)).clicked() {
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

/// One search hit with Open / Show folder buttons (or a link to the Windows Toolbox page for a
/// system document).
pub fn hit_row(ui: &mut Ui, h: &Hit, open: &mut Option<(String, bool)>, goto: &mut Option<Tab>) {
    ui.horizontal_wrapped(|ui| {
        pill(ui, None, &format!("[{}]", h.n), VIOLET);
        ui.label(semi(&h.title));
        ui.label(caption(format!("score {:.2}", h.score)));
    });
    ui.horizontal_wrapped(|ui| match h.kind {
        DocKind::File => {
            ui.label(RichText::new(crate::safety::clip_text(&h.path, 120)).monospace().size(11.5).color(MUTED));
            if crate::cmd::can_open_file(&h.path) && ui.small_button(format!("{}  Open", icon::ARROW_SQUARE_OUT)).clicked() {
                *open = Some((h.path.clone(), false));
            }
            if ui.small_button(format!("{}  Show folder", icon::FOLDER_OPEN)).clicked() {
                *open = Some((h.path.clone(), true));
            }
        }
        DocKind::System => {
            ui.label(caption("System facts collected by Windows Toolbox"));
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
    #[cfg(not(windows))]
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
