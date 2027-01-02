//! Models page: one card that says what Chat and agents use right now, a model picker
//! (with sizes and what fits this PC), and collapsed “add another provider” cards. Every change
//! saves by itself; there is no Save button.

#![forbid(unsafe_code)]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};

use crate::agents_page::{demo_banner, kind_index};
use crate::icons as icon;
use crate::llm::{self, AuthStyle, Preset, ProviderKind};
use crate::manage::Job;
use crate::secrets;
use crate::theme::{
    self, caption, card, disclosure, ink, muted, notice, num, page_header, pill, semi, ACCENT, AMBER, BORDER, GREEN, RED, TEAL, TEXT,
};
use crate::App;

const GB: f64 = 1_073_741_824.0;

/// How well a model of a given size runs on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Fits in video memory: fast.
    Gpu,
    /// Does not fit the GPU but fits in system memory: works, slower.
    Slow,
    /// Too big for this PC.
    TooBig,
    /// The size is not known.
    Unknown,
}

/// Rough memory a model needs: the file plus about 20 % and 0.5 GB for the conversation.
pub fn needed_gb(size_bytes: u64) -> f64 {
    size_bytes as f64 / GB * 1.2 + 0.5
}

pub fn fit(size_bytes: u64, vram_mb: Option<u32>, ram_bytes: u64) -> Fit {
    if size_bytes == 0 {
        return Fit::Unknown;
    }
    let need = needed_gb(size_bytes);
    if vram_mb.is_some_and(|v| need <= f64::from(v) / 1024.0 * 0.95) {
        Fit::Gpu
    } else if ram_bytes > 0 && need <= ram_bytes as f64 / GB * 0.6 {
        Fit::Slow
    } else if ram_bytes == 0 {
        Fit::Unknown
    } else {
        Fit::TooBig
    }
}

/// The best model to recommend: the largest one that fits the GPU (better answers), else the
/// smallest one that at least fits memory. Embedding models are not passed in.
pub fn recommend(models: &[(String, u64)], vram_mb: Option<u32>, ram_bytes: u64) -> Option<String> {
    let gpu = models.iter().filter(|(_, s)| fit(*s, vram_mb, ram_bytes) == Fit::Gpu).max_by_key(|(_, s)| *s);
    if let Some((n, _)) = gpu {
        return Some(n.clone());
    }
    models.iter().filter(|(_, s)| fit(*s, vram_mb, ram_bytes) == Fit::Slow).min_by_key(|(_, s)| *s).map(|(n, _)| n.clone())
}

pub fn size_text(bytes: u64) -> String {
    if bytes == 0 {
        String::new()
    } else if bytes >= 500_000_000 {
        // decimal units, the same as `ollama list`
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{} MB", (bytes as f64 / 1e6).round() as u64)
    }
}

fn ram_total() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| {
        sysinfo::System::new().ok().map_or(0, |mut sys| {
            sys.refresh_memory();
            sys.total_memory()
        })
    })
}

/// One plain sentence for a Copilot status (the full text, with paths, goes under Details).
pub fn copilot_short(st: &llm::copilot::Status) -> &'static str {
    match st {
        llm::copilot::Status::Ready { .. } => "Installed",
        llm::copilot::Status::Shim(_) => "Not installed (only VS Code's helper was found, which cannot be used here)",
        llm::copilot::Status::NotFound => "Not installed",
        llm::copilot::Status::Refused(_) => "Found, but it is not signed, so the app will not start it",
        llm::copilot::Status::Broken(_) => "Installed, but it did not start properly",
    }
}

impl App {
    pub(crate) fn agent_settings_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 14.0;
        self.agents.ensure_detected(ctx, false);
        self.gpu.want(Duration::from_secs(10));
        let mut refresh = false;
        let recent_save = self.agents.saved_at.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        page_header(
            ui,
            icon::PLUGS_CONNECTED,
            "Models",
            "Optional: your chosen model; Ollama on this PC is preferred. Personal details are removed first for cloud.",
            |ui| {
                if recent_save {
                    pill(ui, Some(icon::CHECK_CIRCLE), "Saved", GREEN());
                    ui.ctx().request_repaint_after(Duration::from_millis(500));
                }
                if self.agents.detect.loading() {
                    crate::theme::spinner(ui);
                } else if ui.button(format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                    refresh = true;
                }
            },
        );
        demo_banner(ui);
        self.ai_setup_poll(ctx);
        self.ai_setup_card(ui, ctx);
        self.status_card(ui, ctx);
        self.optional_section(ui, ctx);
        self.privacy_card(ui);
        self.more_settings(ui, ctx);
        if refresh {
            self.agents.sizes = Job::new();
            self.agents.ensure_detected(ctx, true);
        }
        self.autosave(ctx);
        ui.add_space(28.0);
    }

    /// Saves the edited settings as soon as they are valid and no text box is being typed in.
    fn autosave(&mut self, ctx: &egui::Context) {
        let a = &mut self.agents;
        if a.settings_draft == a.settings {
            return;
        }
        if ctx.memory(|m| m.focused()).is_some() {
            return; // still typing
        }
        let d = a.settings_draft.clone();
        match d.validate().and_then(|()| llm::save_settings(&d)) {
            Ok(()) => {
                a.settings = d;
                a.saved_at = Some(Instant::now());
                a.settings_msg = None;
                a.redetect();
                a.chat.chosen = false;
                a.chat.selected = None;
                self.status = "Model settings saved".to_owned();
            }
            Err(e) => a.settings_msg = Some((false, e)),
        }
    }

    /// “You're set up” plus the model picker.
    fn status_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let s = self.agents.settings.clone();
        let detected = self.agents.detected.clone();
        let detecting = self.agents.detect.loading();
        if let Some((false, m)) = &self.agents.settings_msg {
            notice(ui, RED(), |ui| {
                ui.add(egui::Label::new(RichText::new(m).color(RED())).wrap());
            });
        } else if let Some((true, m)) = &self.agents.settings_msg {
            notice(ui, GREEN(), |ui| {
                ui.add(egui::Label::new(RichText::new(m).color(GREEN())).wrap());
            });
        }
        let info = self.gpu.snapshot();
        let gpu = crate::gpu::gpu_facts(&info);
        let vram = gpu.as_ref().map(|g| g.total_mb);
        let ram = ram_total();
        // sizes of installed models (for the picker)
        if let Some(Ok(names)) = detected.as_ref().map(|d| &d.ollama) {
            let known = self.agents.sizes.ok().map_or(0, Vec::len);
            if !self.agents.sizes.loading() && self.agents.sizes.err().is_none() && known != names.len() {
                let o = s.ollama.clone();
                self.agents.sizes.start(ctx, move || llm::ollama_models_sized(&o));
            }
        }
        let sizes: Vec<(String, u64)> = self.agents.sizes.ok().cloned().unwrap_or_default();
        let chat_sizes: Vec<(String, u64)> = sizes.iter().filter(|(n, _)| !n.contains("embed")).cloned().collect();
        let recommended = recommend(&chat_sizes, vram, ram);
        let mut use_it: Option<llm::ModelOption> = None;
        let mut copy_cmd = false;
        card(ui, |ui| {
            let Some(d) = &detected else {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(ink("Looking for Copilot, Ollama and other models on this PC…"));
                });
                return;
            };
            let mut opts = d.options(&s);
            let current = d.best(&s);
            // the one in use first, then the recommended one, then the rest in their order
            opts.sort_by_key(|o| {
                if current.as_ref() == Some(o) {
                    0
                } else if o.kind == ProviderKind::Ollama && recommended.as_deref() == Some(o.model.as_str()) {
                    1
                } else {
                    2
                }
            });
            ui.horizontal(|ui| {
                if let Some(c) = &current {
                    theme::icon_badge(ui, icon::CHECK_CIRCLE, GREEN(), 40.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(theme::h2("You're set up"));
                        ui.add(
                            egui::Label::new(ink(format!("Chat and agents use {} · {}", c.kind.label_short(), c.model)).size(15.0)).wrap(),
                        );
                        let (w, cloud) = crate::chat_page::where_label(&s, c.kind);
                        ui.label(
                            RichText::new(if cloud {
                                "Cloud: your question leaves this PC"
                            } else {
                                "Runs on this PC, nothing is sent out"
                            })
                            .size(12.5)
                            .color(if cloud { AMBER() } else { GREEN() }),
                        );
                        let _ = w;
                    });
                } else {
                    if !crate::graphics::spot_inline(ui, "offline", 64.0) {
                        theme::icon_badge(ui, icon::WARNING, AMBER(), 40.0);
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(theme::h2("No model is ready yet"));
                        ui.add(
                            egui::Label::new(muted(
                                "The easiest start is free and runs on this PC: install Ollama, then download one model.",
                            ))
                            .wrap(),
                        );
                    });
                }
                if detecting {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        crate::theme::spinner(ui);
                    });
                }
            });
            if current.is_none() {
                ui.label(caption("Follow the setup card above: one button for the step that is missing. Or add a cloud provider below."));
                let _ = &mut copy_cmd;
            }
            if !opts.is_empty() {
                ui.separator();
                ui.label(semi("Choose the model").color(TEXT()));
                let hw = {
                    let mut t = match &gpu {
                        Some(g) => format!("Your GPU: {} · {:.1} GB video memory", g.name, f64::from(g.total_mb) / 1024.0),
                        None => "No NVIDIA GPU found, so models run on the processor".to_owned(),
                    };
                    if ram > 0 {
                        t.push_str(&format!(" · {:.0} GB RAM", ram as f64 / GB));
                    }
                    t
                };
                ui.label(caption(hw));
                for o in &opts {
                    let is_current = current.as_ref().is_some_and(|c| c == o);
                    let size = sizes.iter().find(|(n, _)| *n == o.model).map_or(0, |(_, b)| *b);
                    let f = if o.kind == ProviderKind::Ollama { fit(size, vram, ram) } else { Fit::Unknown };
                    let rec = o.kind == ProviderKind::Ollama && recommended.as_deref() == Some(o.model.as_str());
                    egui::Frame::new()
                        .fill(if is_current {
                            theme::surface([24, 44, 40], [226, 244, 236])
                        } else {
                            theme::surface([26, 30, 40], [243, 245, 249])
                        })
                        .stroke(egui::Stroke::new(1.0, if is_current { GREEN() } else { BORDER() }))
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(ink(&o.model).size(15.0));
                                        if size > 0 {
                                            ui.label(muted(size_text(size)));
                                        }
                                        if rec {
                                            pill(ui, Some(icon::STAR), "Recommended for this PC", GREEN());
                                        } else {
                                            match f {
                                                Fit::Gpu => pill(ui, Some(icon::CHECK), "Fits your GPU", GREEN()),
                                                Fit::Slow => pill(ui, Some(icon::CLOCK), "Slower: uses system memory", AMBER()),
                                                Fit::TooBig => pill(ui, Some(icon::WARNING), "Too big for this PC", RED()),
                                                Fit::Unknown => {}
                                            }
                                        }
                                    });
                                    let (w, cloud) = crate::chat_page::where_label(&s, o.kind);
                                    ui.label(RichText::new(format!("{} · {w}", o.kind.label_short())).size(12.5).color(if cloud {
                                        AMBER()
                                    } else {
                                        crate::theme::MUTED()
                                    }));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if is_current {
                                        pill(ui, Some(icon::CHECK), "In use", GREEN());
                                    } else if ui.button("Use this one").clicked() {
                                        use_it = Some(o.clone());
                                    }
                                });
                            });
                        });
                }
                ui.label(caption("Picking a model saves it right away. Each agent can still choose its own in its editor."));
            }
        });
        if copy_cmd {
            ctx.copy_text("ollama pull llama3.2:3b".to_owned());
            self.status = "Copied: ollama pull llama3.2:3b".to_owned();
        }
        if let Some(o) = use_it {
            self.use_model(o, ctx);
            self.agents.saved_at = Some(Instant::now());
        }
    }

    fn optional_section(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut open = self.agents.open[0];
        disclosure(ui, &mut open, "Optional: add another provider");
        self.agents.open[0] = open;
        if !open {
            return;
        }
        ui.label(caption("You do not need these. Ollama on this PC is enough for Chat, agents and “Know my PC”."));
        self.copilot_card(ui, ctx);
        self.openai_card(ui, ctx);
    }

    fn provider_title(ui: &mut Ui, title: &str, sub: &str, color: Color32, ic: &str, status: (&str, Color32)) {
        ui.horizontal(|ui| {
            theme::icon_badge(ui, ic, color, 36.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(theme::h2(title));
                    pill(ui, None, status.0, status.1);
                });
                ui.add(egui::Label::new(muted(sub)).wrap());
            });
        });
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
                    crate::theme::spinner(ui);
                    ui.label(muted("Testing…"));
                } else if let Some(m) = j.ok() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {m}", icon::CHECK_CIRCLE)).color(GREEN())).wrap());
                } else if let Some(e) = j.err() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING)).color(RED())).wrap());
                }
            }
        });
    }

    fn copilot_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let detected = self.agents.detected.clone();
        let st = detected.as_ref().map(|d| d.copilot.clone());
        let ready = st.as_ref().is_some_and(llm::copilot::Status::ready);
        let installing = self.agents.copilot_install.loading();
        let is_default = self.agents.settings.default_provider == ProviderKind::Copilot;
        let (mut install, mut sign_in, mut use_it, mut copy) = (false, false, false, false);
        let (mut save_token, mut remove_token) = (false, false);
        let store_blocked = crate::package_identity::store_restrictions_active();
        let winget = !store_blocked && (crate::winget::winget_path().is_some() || llm::demo_mode());
        let progress = self.agents.install_prog.lock().map(|g| g.clone()).unwrap_or_default();
        let elapsed = self.agents.copilot_install_at.map_or(0, |t| t.elapsed().as_secs());
        card(ui, |ui| {
            let status = match (&st, ready) {
                (_, true) => ("Installed", GREEN()),
                (None, _) => ("Checking…", crate::theme::MUTED()),
                _ => ("Not installed", AMBER()),
            };
            Self::provider_title(
                ui,
                "GitHub Copilot",
                "Use your Copilot subscription. The app switches every Copilot tool off (no files, shell or web); it only answers questions. Your question goes to GitHub.",
                ACCENT(),
                icon::SPARKLE,
                status,
            );
            if installing {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(ink(format!("Installing… {elapsed} s")));
                });
                ui.add(
                    egui::Label::new(caption(if progress.is_empty() { "starting winget…".to_owned() } else { progress.clone() })).wrap(),
                );
                ui.label(caption("This runs as you, without administrator rights. It usually takes one or two minutes."));
            } else if !ready && st.is_some() {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            winget,
                            egui::Button::new(format!("{}  Install Copilot CLI", icon::DOWNLOAD_SIMPLE)).min_size(egui::vec2(190.0, 32.0)),
                        )
                        .clicked()
                    {
                        install = true;
                    }
                    if store_blocked {
                        ui.label(caption(
                            "The Microsoft Store build cannot install other programs. Install the CLI yourself, then return here.",
                        ));
                    } else if !winget {
                        ui.label(caption("winget was not found on this PC"));
                    }
                });
                if !store_blocked && !winget {
                    ui.horizontal(|ui| {
                        ui.label(caption("Install “App Installer” from the Microsoft Store, or run:"));
                        ui.label(num("npm install -g @github/copilot"));
                    });
                } else if !store_blocked {
                    if let Some(Err(e)) = self.agents.copilot_install.data.as_ref().map(|r| r.as_ref().map(|_| ())) {
                        ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING)).color(RED()).size(12.5)).wrap());
                    }
                }
                if let Some(s) = &st {
                    ui.label(caption(copilot_short(s)));
                }
            } else if ready {
                ui.horizontal(|ui| {
                    if ui.button(format!("{}  Sign in with GitHub", icon::ARROW_SQUARE_OUT)).clicked() {
                        sign_in = true;
                    }
                    if is_default {
                        pill(ui, Some(icon::CHECK), "In use", GREEN());
                    } else if ui.button("Use Copilot for Chat and agents").clicked() {
                        use_it = true;
                    }
                });
                ui.label(caption("Sign in once; it opens Copilot's own sign-in in a console window. Then test it."));
                self.test_row(ui, ctx, ProviderKind::Copilot);
            }
            let mut d = self.agents.open[2];
            disclosure(ui, &mut d, "Details");
            self.agents.open[2] = d;
            if d {
                if let Some(s) = detected.as_ref().and_then(|d| d.problem(ProviderKind::Copilot)) {
                    ui.add(egui::Label::new(caption(s)).wrap());
                }
                ui.horizontal(|ui| {
                    ui.label(num("winget install GitHub.Copilot"));
                    if ui.small_button("Copy").clicked() {
                        copy = true;
                    }
                });
                let c = &mut self.agents.settings_draft.copilot;
                egui::Grid::new("copilot_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(110.0).show(ui, |ui| {
                    ui.label(muted("Copilot CLI path"));
                    ui.add(egui::TextEdit::singleline(&mut c.cli_path).hint_text("found automatically").desired_width(380.0));
                    ui.end_row();
                    ui.label(muted("Model"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut c.model).desired_width(180.0));
                        ui.menu_button("Suggestions", |ui| {
                            for m in llm::COPILOT_MODELS {
                                if ui.button(m).clicked() {
                                    c.model = m.to_owned();
                                    ui.close();
                                }
                            }
                        });
                    });
                    ui.end_row();
                    ui.label(muted("Or a token"));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.agents.token_input)
                                .password(true)
                                .hint_text("github_pat_…")
                                .desired_width(240.0),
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
                    ui.add(
                        egui::Label::new(caption(if self.agents.token_saved {
                            "A token is saved in Windows Credential Manager."
                        } else {
                            "Fine-grained token with the “Copilot Requests” permission (optional; sign-in is easier)."
                        }))
                        .wrap(),
                    );
                    ui.end_row();
                });
                ui.checkbox(
                    &mut self.agents.settings_draft.copilot.allow_unsigned,
                    "Allow an unsigned copilot.exe (off: only digitally signed builds start)",
                );
            }
        });
        if copy {
            ctx.copy_text("winget install GitHub.Copilot".to_owned());
            self.status = "Copied: winget install GitHub.Copilot".to_owned();
        }
        if install {
            let prog = std::sync::Arc::clone(&self.agents.install_prog);
            if let Ok(mut g) = prog.lock() {
                g.clear();
            }
            self.agents.copilot_install_at = Some(Instant::now());
            self.agents.copilot_install.start(ctx, move || crate::winget::install(crate::winget::COPILOT_ID, &prog));
        }
        if installing {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        if !installing && self.agents.copilot_install_at.is_some() && self.agents.copilot_install.ok().is_some() {
            self.agents.copilot_install_at = None;
            self.status = "GitHub Copilot CLI installed. Now sign in.".to_owned();
            self.agents.open[1] = true;
            self.agents.ensure_detected(ctx, true);
        }
        if sign_in {
            let c = self.agents.settings_draft.copilot.clone();
            self.status = match llm::copilot::sign_in(&c) {
                Ok(m) | Err(m) => m,
            };
        }
        if use_it {
            let model = self.agents.settings.copilot.model.clone();
            self.use_model(llm::ModelOption { kind: ProviderKind::Copilot, model }, ctx);
            self.agents.saved_at = Some(Instant::now());
        }
        if save_token {
            let t = std::mem::take(&mut self.agents.token_input);
            self.status = match secrets::check_github_token(&t).and_then(|()| secrets::store(secrets::COPILOT_TOKEN, &t)) {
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

    fn openai_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let detected = self.agents.detected.clone();
        let ready = detected.as_ref().is_some_and(|d| d.ready(ProviderKind::OpenAi));
        let is_default = self.agents.settings.default_provider == ProviderKind::OpenAi;
        let (mut save_key, mut remove_key, mut use_it) = (false, false, false);
        card(ui, |ui| {
            Self::provider_title(
                ui,
                "OpenAI-compatible",
                "OpenAI, Azure OpenAI, Groq, LM Studio, or any server with a /chat/completions address. Your question goes to that server.",
                TEAL(),
                icon::GLOBE_SIMPLE,
                if ready { ("Ready", GREEN()) } else { ("Not set up", AMBER()) },
            );
            let o = &mut self.agents.settings_draft.openai;
            egui::Grid::new("openai_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(110.0).show(ui, |ui| {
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
                ui.label(muted("Address"));
                ui.add(egui::TextEdit::singleline(&mut o.base_url).desired_width(380.0));
                ui.end_row();
                ui.label(muted("Model"));
                ui.add(egui::TextEdit::singleline(&mut o.model).desired_width(220.0));
                ui.end_row();
                ui.label(muted("API key"));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agents.key_input)
                            .password(true)
                            .hint_text(if self.agents.key_saved { "saved. Type to replace" } else { "paste the key" })
                            .desired_width(240.0),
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
                ui.add(egui::Label::new(caption("The key is kept in Windows Credential Manager, never in a file or log.")).wrap());
                ui.end_row();
            });
            if let Err(e) = llm::validate_base_url(&self.agents.settings_draft.openai.base_url) {
                ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING)).color(AMBER()).size(12.5)).wrap());
            }
            self.test_row(ui, ctx, ProviderKind::OpenAi);
            if ready {
                if is_default {
                    pill(ui, Some(icon::CHECK), "In use", GREEN());
                } else if ui.button("Use it for Chat and agents").clicked() {
                    use_it = true;
                }
            }
            let mut d = self.agents.open[4];
            disclosure(ui, &mut d, "Details");
            self.agents.open[4] = d;
            if d {
                let o = &mut self.agents.settings_draft.openai;
                let al = |a: AuthStyle| match a {
                    AuthStyle::Bearer => "Authorization: Bearer",
                    AuthStyle::ApiKeyHeader => "api-key header (Azure keys)",
                    AuthStyle::None => "No key (local servers)",
                };
                ui.horizontal(|ui| {
                    ui.label(muted("Key sent as"));
                    egui::ComboBox::from_id_salt("openai_auth").selected_text(al(o.auth)).width(240.0).show_ui(ui, |ui| {
                        for a in [AuthStyle::Bearer, AuthStyle::ApiKeyHeader, AuthStyle::None] {
                            ui.selectable_value(&mut o.auth, a, al(a));
                        }
                    });
                });
                ui.label(caption("HTTPS is required except for servers on this PC."));
            }
        });
        if save_key {
            let k = std::mem::take(&mut self.agents.key_input);
            self.status = match secrets::store(secrets::OPENAI_KEY, &k) {
                Ok(()) => {
                    self.agents.key_saved = true;
                    self.agents.saved_at = Some(Instant::now());
                    self.agents.redetect();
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
                    self.agents.redetect();
                    "API key removed".to_owned()
                }
                Err(e) => e,
            };
        }
        if use_it {
            let model = self.agents.settings.openai.model.clone();
            self.use_model(llm::ModelOption { kind: ProviderKind::OpenAi, model }, ctx);
            self.agents.saved_at = Some(Instant::now());
        }
    }

    fn privacy_card(&mut self, ui: &mut Ui) {
        let s = &mut self.agents.settings_draft;
        card(ui, |ui| {
            ui.label(theme::h2("Privacy"));
            ui.checkbox(&mut s.redact_cloud, "Hide personal details before sending to cloud providers (Copilot, OpenAI, Azure, Groq)");
            ui.checkbox(&mut s.redact_local, "Also hide them for models on this PC (Ollama, LM Studio)");
            ui.label(caption(
                "Your Windows user name, PC name, e-mail, IP and MAC addresses are replaced with <user>, <pc>, <email>, <ip>, <mac>.",
            ));
            let mut o = self.agents.open[3];
            disclosure(ui, &mut o, "See an example");
            self.agents.open[3] = o;
            if o {
                let sample = r"C:\Users\dana\AppData\Local\Temp\setup.exe on Dana-PC, dana@example.com, 192.168.1.20";
                ui.add(egui::Label::new(caption(format!("Before: {sample}"))).wrap());
                ui.add(
                    egui::Label::new(
                        caption(format!("Sent as: {}", crate::agents::Redactor::new("dana", "Dana-PC").apply(sample))).color(GREEN()),
                    )
                    .wrap(),
                );
            }
        });
    }

    /// Ollama address and the time limit: rarely needed.
    fn more_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut open = self.agents.open[5];
        disclosure(ui, &mut open, "More settings");
        self.agents.open[5] = open;
        if !open {
            return;
        }
        card(ui, |ui| {
            let s = &mut self.agents.settings_draft;
            egui::Grid::new("more_form").num_columns(2).spacing([18.0, 10.0]).min_col_width(150.0).show(ui, |ui| {
                ui.label(muted("Ollama address"));
                ui.add(egui::TextEdit::singleline(&mut s.ollama.base_url).desired_width(300.0));
                ui.end_row();
                ui.label(muted("Time limit per request"));
                ui.add(egui::DragValue::new(&mut s.timeout_secs).range(10..=600).suffix(" s"));
                ui.end_row();
            });
            self.test_row(ui, ctx, ProviderKind::Ollama);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GBU: u64 = 1_073_741_824;

    #[test]
    fn a_4_gb_card_fits_the_3b_model_but_not_the_bigger_one() {
        let ram = 32 * GBU;
        let vram = Some(4096);
        assert_eq!(fit(2 * GBU, vram, ram), Fit::Gpu);
        assert_eq!(fit(3 * GBU + GBU / 3, vram, ram), Fit::Slow, "3.3 GB + overhead is more than 4 GB of video memory");
        assert_eq!(fit(60 * GBU, vram, ram), Fit::TooBig);
        assert_eq!(fit(0, vram, ram), Fit::Unknown);
        // no GPU: memory decides
        assert_eq!(fit(2 * GBU, None, 16 * GBU), Fit::Slow);
    }

    #[test]
    fn the_recommendation_is_the_biggest_that_fits_the_gpu() {
        let ram = 32 * GBU;
        let models = vec![
            ("gemma4:latest".to_owned(), 3_300_000_000),
            ("llama3.2:3b".to_owned(), 2_020_000_000),
            ("tiny:1b".to_owned(), 700_000_000),
        ];
        assert_eq!(recommend(&models, Some(4096), ram).as_deref(), Some("llama3.2:3b"));
        // 12 GB card: the biggest one fits
        assert_eq!(recommend(&models, Some(12 * 1024), ram).as_deref(), Some("gemma4:latest"));
        // no GPU: the smallest that fits memory (fastest on the processor)
        assert_eq!(recommend(&models, None, ram).as_deref(), Some("tiny:1b"));
        // nothing fits
        assert_eq!(recommend(&[("huge:70b".to_owned(), 40 * GBU)], Some(4096), 8 * GBU), None);
        assert_eq!(recommend(&[], Some(4096), ram), None);
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_text(3_300_000_000), "3.3 GB");
        assert_eq!(size_text(274_000_000), "274 MB");
        assert_eq!(size_text(0), "");
        assert!(copilot_short(&llm::copilot::Status::Shim("C:\\Users\\x\\copilot".to_owned())).len() < 100, "no long paths in the summary");
        assert!(!copilot_short(&llm::copilot::Status::Shim("C:\\Users\\x\\copilot".to_owned())).contains("Users"));
    }
}
