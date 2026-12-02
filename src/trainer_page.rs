//! The GPU Trainer page: live GPU numbers, the idle-trainer controls, its log and its settings.
//! The work happens on the `gpu` and `trainer` threads; this file only shows state and turns
//! clicks into commands.

#![forbid(unsafe_code)]
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};

use crate::gpu::{Gpu, GpuStatus};
use crate::icons as icon;
use crate::theme::{
    self, caption, card, muted, notice, num, page_header, pill, primary_button, semi, ACCENT, AMBER, BORDER, GREEN, MUTED, RED, TEXT,
    VIOLET,
};
use crate::trainer::{self, Cmd, Mode, OnActivity, Phase, Trainer, TrainerConfig, View};
use crate::{App, Tab};

pub struct TrainerUi {
    pub gpu: Arc<Gpu>,
    pub trainer: Trainer,
    draft: TrainerConfig,
    args_text: String,
    loaded: bool,
    pub settings_open: Option<bool>,
    confirm_open: bool,
    ack: bool,
    msg: Option<(bool, String)>,
}

impl TrainerUi {
    pub fn new(ctx: &egui::Context) -> Self {
        if crate::llm::demo_mode() {
            seed_demo();
        }
        let gpu = Gpu::spawn(ctx.clone());
        let trainer = Trainer::spawn(ctx.clone(), Arc::clone(&gpu));
        Self {
            gpu,
            trainer,
            draft: TrainerConfig::default(),
            args_text: String::new(),
            loaded: false,
            settings_open: None,
            confirm_open: false,
            ack: false,
            msg: None,
        }
    }

    fn load_draft(&mut self, v: &View) {
        self.draft = v.config.clone();
        self.args_text = v.config.args.join("\n");
        self.loaded = true;
    }

    /// The draft with the arguments text turned back into a list (one per line, blank lines dropped).
    fn draft_config(&self) -> TrainerConfig {
        let mut c = self.draft.clone();
        c.program = c.program.trim().to_owned();
        c.work_dir = c.work_dir.trim().to_owned();
        c.args = self.args_text.lines().map(|l| l.trim_end().to_owned()).filter(|l| !l.trim().is_empty()).collect();
        c
    }

    fn save(&mut self, confirm: bool) {
        let c = self.draft_config();
        let r = c.validate().and_then(|()| if confirm { trainer::confirm(&c) } else { Ok(()) }).and_then(|()| trainer::save_config(&c));
        match r {
            Ok(()) => {
                self.msg = Some((true, if confirm { "Saved and confirmed.".to_owned() } else { "Saved.".to_owned() }));
                self.trainer.send(Cmd::SetConfig(Box::new(c)));
            }
            Err(e) => self.msg = Some((false, e)),
        }
    }
}

/// Preview build only: a ready-made, confirmed setup so the page is not empty.
fn seed_demo() {
    let mut c = TrainerConfig::default();
    let (_, prog, args, _) = trainer::PRESETS[0];
    c.program = prog.to_owned();
    c.args = args.iter().map(|s| (*s).to_owned()).collect();
    c.enabled = true;
    c.window_enabled = true;
    let _ = trainer::confirm(&c);
    let _ = trainer::save_config(&c);
}

fn temp_color(t: f32, limit: f32) -> Color32 {
    if t >= limit {
        RED
    } else if t >= limit - 8.0 {
        AMBER
    } else {
        GREEN
    }
}

impl App {
    pub(crate) fn trainer_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.trainer.gpu.want(Duration::from_secs(8));
        let v = self.trainer.trainer.view();
        if !self.trainer.loaded {
            self.trainer.load_draft(&v);
        }
        let info = self.trainer.gpu.snapshot();
        let mut learn = false;
        page_header(ui, icon::CIRCUITRY, "GPU Trainer", "Watch your GPU, and train only while you are away", |ui| {
            learn = crate::ai_learn::how_button(ui, "How this works");
        });
        if learn {
            self.open_ai_learn(crate::ai_learn::AiSection::Training);
        }
        if crate::llm::demo_mode() {
            notice(ui, VIOLET, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(icon::SPARKLE).color(VIOLET));
                    ui.label(semi("Preview build — simulated.").color(VIOLET));
                    ui.label(muted("The GPU numbers and the training program are made up; nothing is started."));
                });
            });
            ui.add_space(4.0);
        }
        if v.elevated {
            notice(ui, RED, |ui| {
                ui.label(
                    RichText::new(format!("{}  Windows Toolbox is running as administrator.", icon::WARNING))
                        .color(RED)
                        .family(theme::semibold_family()),
                );
                ui.add(egui::Label::new(muted("The trainer will not start a program while this app is elevated, because that program would inherit administrator rights. Close the app and open it normally (not “Run as administrator”).")).wrap());
            });
            ui.add_space(4.0);
        }
        self.gpu_card(ui, &info, v.config.max_temp_c as f32);
        ui.add_space(6.0);
        self.trainer_card(ui, &v, &info);
        ui.add_space(6.0);
        self.trainer_settings(ui, &v);
        self.trainer_confirm_dialog(ctx);
        ui.add_space(10.0);
    }

    fn gpu_card(&mut self, ui: &mut Ui, info: &crate::gpu::GpuInfo, limit: f32) {
        card(ui, |ui| {
            let Some(s) = info.samples.first().filter(|_| info.status == GpuStatus::Ok) else {
                ui.horizontal(|ui| {
                    theme::icon_badge(ui, icon::CIRCUITRY, MUTED, 36.0);
                    ui.vertical(|ui| {
                        ui.label(theme::h2("GPU"));
                        match &info.status {
                            GpuStatus::Starting => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(muted("Reading the GPU…"));
                                });
                            }
                            GpuStatus::Missing(m) => {
                                ui.add(egui::Label::new(RichText::new(m).color(AMBER)).wrap());
                                ui.add(egui::Label::new(caption("You can still use “Start now” to run a program on any hardware; automatic running needs an NVIDIA GPU.")).wrap());
                            }
                            GpuStatus::Error(m) => {
                                ui.add(egui::Label::new(RichText::new(m).color(RED)).wrap());
                            }
                            GpuStatus::Ok => {}
                        }
                    });
                });
                return;
            };
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::CIRCUITRY, GREEN, 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(theme::h2(&s.name));
                    let mut bits = vec![format!("driver {}", s.driver)];
                    if let Some(t) = s.mem_total_mb {
                        bits.push(format!("{:.1} GB memory", t / 1024.0));
                    }
                    if let (Some(a), Some(b)) = (s.sm_mhz, s.mem_mhz) {
                        bits.push(format!("{a:.0} MHz core · {b:.0} MHz memory"));
                    }
                    if info.samples.len() > 1 {
                        bits.push(format!("{} GPUs, showing the first", info.samples.len()));
                    }
                    ui.label(caption(bits.join(" · ")));
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let size = 104.0;
                let util = s.util.unwrap_or(0.0);
                theme::gauge(ui, "gpu_util", util / 100.0, theme::level_color(util / 100.0), &format!("{util:.0}%"), "GPU load", size);
                let t = s.temp.unwrap_or(0.0);
                theme::gauge(
                    ui,
                    "gpu_temp",
                    t / 100.0,
                    temp_color(t, limit),
                    &s.temp.map_or("n/a".to_owned(), |t| format!("{t:.0}°C")),
                    "Temperature",
                    size,
                );
                let m = s.mem_frac().unwrap_or(0.0);
                theme::gauge(
                    ui,
                    "gpu_mem",
                    m,
                    theme::level_color(m),
                    &s.mem_used_mb.map_or("n/a".to_owned(), |u| format!("{:.1} GB", u / 1024.0)),
                    "Video memory",
                    size,
                );
                let p = match (s.power_w, s.power_limit_w) {
                    (Some(p), Some(l)) if l > 0.0 => p / l,
                    _ => 0.0,
                };
                theme::gauge(ui, "gpu_pow", p, ACCENT, &s.power_w.map_or("n/a".to_owned(), |p| format!("{p:.0} W")), "Power", size);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    let util_h: Vec<f32> = info.history.iter().map(|p| p.util).collect();
                    let temp_h: Vec<f32> = info.history.iter().map(|p| p.temp).collect();
                    ui.label(caption("Load, last few minutes"));
                    theme::sparkline(ui, &util_h, 100.0, theme::level_color(util / 100.0), 38.0);
                    ui.label(caption(format!("Temperature (limit {limit:.0}°C)")));
                    theme::sparkline(ui, &temp_h, limit.max(90.0), temp_color(t, limit), 38.0);
                });
            });
        });
    }

    fn trainer_card(&mut self, ui: &mut Ui, v: &View, info: &crate::gpu::GpuInfo) {
        let mut cmd: Option<Cmd> = None;
        let mut toggle_auto: Option<bool> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (ic, col) = match v.phase {
                    Phase::Running => (icon::PLAY, GREEN),
                    Phase::Paused => (icon::PAUSE, AMBER),
                    Phase::Idle => (icon::CLOCK_COUNTER_CLOCKWISE, ACCENT),
                };
                theme::icon_badge(ui, ic, col, 36.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(theme::h2("Idle trainer"));
                        match v.phase {
                            Phase::Running => pill(
                                ui,
                                Some(icon::PLAY),
                                if v.mode == Mode::Manual { "Training (started by you)" } else { "Training" },
                                GREEN,
                            ),
                            Phase::Paused => pill(ui, Some(icon::PAUSE), "Paused", AMBER),
                            Phase::Idle => pill(
                                ui,
                                None,
                                if v.config.enabled { "Armed" } else { "Off" },
                                if v.config.enabled { ACCENT } else { MUTED },
                            ),
                        }
                    });
                    ui.add(egui::Label::new(muted(&v.status)).wrap());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_start = v.phase == Phase::Idle && v.confirmed && !v.elevated;
                    match v.phase {
                        Phase::Idle => {
                            if primary_button(ui, can_start, format!("{}  Start now", icon::PLAY))
                                .on_disabled_hover_text(if v.confirmed {
                                    "Not available right now"
                                } else {
                                    "Confirm the command under Settings first"
                                })
                                .clicked()
                            {
                                cmd = Some(Cmd::Start);
                            }
                        }
                        Phase::Running => {
                            if ui.button(format!("{}  Stop", icon::STOP)).clicked() {
                                cmd = Some(Cmd::Stop);
                            }
                            if ui.button(format!("{}  Pause", icon::PAUSE)).clicked() {
                                cmd = Some(Cmd::Pause);
                            }
                        }
                        Phase::Paused => {
                            if ui.button(format!("{}  Stop", icon::STOP)).clicked() {
                                cmd = Some(Cmd::Stop);
                            }
                            if primary_button(ui, true, format!("{}  Resume", icon::PLAY)).clicked() {
                                cmd = Some(Cmd::Resume);
                            }
                        }
                    }
                });
            });
            if let Some((ok, t)) = &v.last_result {
                ui.label(RichText::new(t).color(if *ok { GREEN } else { RED }));
            }
            ui.separator();
            // The conditions, so "why is it not running?" is never a mystery.
            ui.horizontal_wrapped(|ui| {
                let need = u64::from(v.config.idle_minutes) * 60;
                let idle_ok = v.idle_secs >= need;
                pill(
                    ui,
                    Some(icon::CLOCK_COUNTER_CLOCKWISE),
                    &format!("Away {} of {} min", trainer::fmt_dur(v.idle_secs), v.config.idle_minutes),
                    if idle_ok { GREEN } else { MUTED },
                );
                match v.on_ac {
                    Some(true) => pill(ui, Some(icon::POWER), "On AC power", GREEN),
                    Some(false) => pill(
                        ui,
                        Some(icon::POWER),
                        if v.config.ac_only { "On battery (blocks)" } else { "On battery" },
                        if v.config.ac_only { AMBER } else { MUTED },
                    ),
                    None => pill(ui, Some(icon::POWER), "Power source unknown", MUTED),
                }
                if let Some(t) = info.max_temp() {
                    pill(
                        ui,
                        Some(icon::CIRCUITRY),
                        &format!("GPU {t:.0}°C (limit {})", v.config.max_temp_c),
                        temp_color(t, v.config.max_temp_c as f32),
                    );
                }
                if v.config.window_enabled {
                    let now_ok = trainer::in_window(v.config.window_start_min, v.config.window_end_min, local_minute());
                    pill(
                        ui,
                        Some(icon::CALENDAR_CHECK),
                        &format!("Hours {}–{}", trainer::hhmm(v.config.window_start_min), trainer::hhmm(v.config.window_end_min)),
                        if now_ok { GREEN } else { MUTED },
                    );
                }
            });
            ui.horizontal(|ui| {
                let mut auto = v.config.enabled;
                let enabled = v.confirmed && !v.config.program.is_empty();
                if ui
                    .add_enabled(enabled, egui::Checkbox::new(&mut auto, "Run by itself when I am away"))
                    .on_disabled_hover_text("Confirm the command under Settings first")
                    .changed()
                {
                    toggle_auto = Some(auto);
                }
                ui.label(caption("The app must be open (it can be minimised)."));
            });
            ui.separator();
            let s = &v.stats;
            ui.horizontal_wrapped(|ui| {
                ui.label(semi(format!("{:.1} GPU hours", s.hours())));
                ui.label(muted(format!("trained in {} run(s)", s.runs)));
                if v.phase != Phase::Idle {
                    ui.label(muted(format!("· this run {}", trainer::fmt_dur(v.run_secs))));
                    if let Some(pid) = v.pid {
                        ui.label(caption(format!("process {pid}")));
                    }
                } else if s.last_end > 0 {
                    ui.label(muted(format!(
                        "· last run ended {}{}",
                        crate::cmd::local_stamp(s.last_end),
                        s.last_exit.map_or(String::new(), |c| format!(" (exit code {c})"))
                    )));
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(semi("Log"));
                ui.label(caption(format!(
                    "last {} lines · full log: {}",
                    v.log.len().min(trainer::MAX_LOG_LINES),
                    trainer::log_path().display()
                )));
            });
            let text = if v.log.is_empty() {
                "Nothing yet. The program's output appears here.".to_owned()
            } else {
                v.log.iter().cloned().collect::<Vec<_>>().join("\n")
            };
            egui::Frame::new()
                .fill(theme::BG)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("trainer_log")
                        .max_height(190.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(text).monospace().size(12.0).color(TEXT)).wrap());
                        });
                });
        });
        if let Some(a) = toggle_auto {
            let mut c = v.config.clone();
            c.enabled = a;
            match trainer::save_config(&c) {
                Ok(()) => {
                    self.trainer.draft.enabled = a;
                    self.trainer.trainer.send(Cmd::SetConfig(Box::new(c)));
                }
                Err(e) => self.trainer.msg = Some((false, e)),
            }
        }
        if let Some(c) = cmd {
            self.trainer.trainer.send(c);
        }
    }

    fn trainer_settings(&mut self, ui: &mut Ui, v: &View) {
        let open = self.trainer.settings_open.unwrap_or(v.config.program.is_empty() || !v.confirmed);
        let t = &mut self.trainer;
        let mut save = false;
        card(ui, |ui| {
            let header = egui::CollapsingHeader::new(RichText::new(format!("{}  Settings", icon::GEAR_SIX)).family(theme::semibold_family()).size(15.0))
                .id_salt("trainer_settings")
                .open(Some(open))
                .show(ui, |ui| {
                    if !v.confirmed && !v.config.program.is_empty() {
                        notice(ui, AMBER, |ui| {
                            ui.label(RichText::new("This command has not been confirmed yet (or it changed). Press Save and review it.").color(AMBER));
                        });
                    }
                    if let Some(e) = &v.config_error {
                        ui.label(RichText::new(e).color(AMBER));
                    }
                    ui.label(caption("What to run. It is started directly, with these arguments, as you (never as administrator)."));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(muted("Start from:"));
                        for (name, prog, args, _) in trainer::PRESETS {
                            if ui.small_button(*name).clicked() {
                                t.draft.program = (*prog).to_owned();
                                t.args_text = args.join("\n");
                            }
                        }
                    });
                    if let Some((_, _, _, note)) = trainer::PRESETS.iter().find(|(_, p, a, _)| *p == t.draft.program && a.join("\n") == t.args_text) {
                        ui.label(caption(*note));
                    }
                    egui::Grid::new("trainer_form").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                        ui.label(muted("Program"));
                        ui.add(egui::TextEdit::singleline(&mut t.draft.program).hint_text("wsl.exe  or  C:\\Python312\\python.exe").desired_width(460.0));
                        ui.end_row();
                        ui.label(muted("Arguments"));
                        ui.add(egui::TextEdit::multiline(&mut t.args_text).hint_text("one argument per line").font(egui::TextStyle::Monospace).desired_rows(4).desired_width(460.0));
                        ui.end_row();
                        ui.label(muted("Working folder"));
                        ui.add(egui::TextEdit::singleline(&mut t.draft.work_dir).hint_text("optional, e.g. D:\\train").desired_width(460.0));
                        ui.end_row();
                        ui.label(muted("Start after"));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut t.draft.idle_minutes).range(1..=240).suffix(" min"));
                            ui.label(caption("without keyboard or mouse use"));
                        });
                        ui.end_row();
                        ui.label(muted("Power"));
                        ui.checkbox(&mut t.draft.ac_only, "Only on AC power (stop if unplugged)");
                        ui.end_row();
                        ui.label(muted("GPU temperature"));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut t.draft.max_temp_c).range(50..=95).suffix(" °C"));
                            ui.label(caption("stop above this; start again only 5 °C below"));
                        });
                        ui.end_row();
                        ui.label(muted("Allowed hours"));
                        ui.vertical(|ui| {
                            ui.checkbox(&mut t.draft.window_enabled, "Only between these times");
                            if t.draft.window_enabled {
                                ui.horizontal(|ui| {
                                    time_edit(ui, &mut t.draft.window_start_min);
                                    ui.label(muted("to"));
                                    time_edit(ui, &mut t.draft.window_end_min);
                                    ui.label(caption("(may cross midnight)"));
                                });
                            }
                        });
                        ui.end_row();
                        ui.label(muted("When I come back"));
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut t.draft.on_activity, OnActivity::Stop, "Stop it");
                                ui.radio_value(&mut t.draft.on_activity, OnActivity::Pause, "Pause it, resume when I leave");
                            });
                            if t.draft.on_activity == OnActivity::Pause && t.draft.program.trim().eq_ignore_ascii_case("wsl.exe") {
                                ui.add(egui::Label::new(RichText::new("Pause freezes the Windows side only. A Linux program inside WSL keeps running, so use Stop with checkpoints for WSL.").color(AMBER).size(12.0)).wrap());
                            }
                        });
                        ui.end_row();
                    });
                    ui.horizontal(|ui| {
                        if primary_button(ui, true, format!("{}  Save…", icon::CHECK)).clicked() {
                            save = true;
                        }
                        if let Some((ok, m)) = &t.msg {
                            ui.label(RichText::new(m).color(if *ok { GREEN } else { RED }));
                        }
                    });
                });
            if header.header_response.clicked() {
                t.settings_open = Some(!open);
            }
        });
        if save {
            let c = t.draft_config();
            match c.validate() {
                Err(e) => t.msg = Some((false, e)),
                Ok(()) if trainer::is_confirmed(&c) => t.save(false),
                Ok(()) => {
                    t.msg = None;
                    t.ack = false;
                    t.confirm_open = true;
                }
            }
        }
    }

    fn trainer_confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.trainer.confirm_open {
            return;
        }
        let c = self.trainer.draft_config();
        let mut close = false;
        let mut go = false;
        egui::Window::new("Confirm what will run")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(560.0);
                ui.label(muted("Windows Toolbox will start exactly this when you are away (or when you press Start now):"));
                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(c.command_preview()).monospace().size(12.5)).wrap());
                    });
                ui.label(muted(format!(
                    "Working folder: {}",
                    if c.work_dir.is_empty() { "(the trainer's own folder)" } else { &c.work_dir }
                )));
                ui.add_space(4.0);
                for line in [
                    "It runs as you, never as administrator, at below-normal priority.",
                    "It uses your GPU unattended: heat, fan noise and power use are real. The temperature limit stops it.",
                    "Stop kills the program and everything it started. Closing this app does too.",
                    "Nothing is run through a shell; each argument is passed as written.",
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(icon::CHECK_CIRCLE).color(GREEN));
                        ui.add(egui::Label::new(num(line).size(13.0)).wrap());
                    });
                }
                ui.add_space(4.0);
                ui.checkbox(&mut self.trainer.ack, "I trust this program and want it to run on my GPU while I am away");
                ui.horizontal(|ui| {
                    if primary_button(ui, self.trainer.ack, "Confirm and save").clicked() {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if go {
            self.trainer.save(true);
            close = true;
        }
        if close {
            self.trainer.confirm_open = false;
        }
    }

    /// Linux preview only: put the page in the state a screenshot step needs.
    #[cfg(not(windows))]
    pub(crate) fn trainer_shot_setup(&mut self, name: &str) {
        match name {
            "trainer" => self.trainer.trainer.send(Cmd::Start),
            "trainer-settings" => self.trainer.settings_open = Some(true),
            "trainer-confirm" => {
                self.trainer.settings_open = Some(true);
                self.trainer.args_text =
                    "-e\nbash\n-lc\ncd ~/train && exec python train.py --resume_from_checkpoint auto --num_train_epochs 3".to_owned();
                self.trainer.confirm_open = true;
                self.trainer.ack = true;
            }
            _ => {}
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn trainer_shot_ready(&mut self, name: &str) -> bool {
        match name {
            "trainer" => {
                let v = self.trainer.trainer.view();
                v.phase == Phase::Running && v.log.len() >= 7 && self.trainer.gpu.snapshot().history.len() >= 6
            }
            "trainer-settings" | "trainer-confirm" => self.trainer.gpu.snapshot().history.len() >= 3,
            _ => true,
        }
    }

    /// A compact status card for the Agents page.
    pub(crate) fn trainer_mini_card(&mut self, ui: &mut Ui) {
        self.trainer.gpu.want(Duration::from_secs(8));
        let v = self.trainer.trainer.view();
        let info = self.trainer.gpu.snapshot();
        let mut open = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let col = match v.phase {
                    Phase::Running => GREEN,
                    Phase::Paused => AMBER,
                    Phase::Idle => ACCENT,
                };
                theme::icon_badge(ui, icon::CIRCUITRY, col, 36.0);
                let w = (ui.available_width() - 150.0).max(200.0);
                ui.vertical(|ui| {
                    ui.set_max_width(w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(semi("GPU Idle Trainer"));
                        match v.phase {
                            Phase::Running => pill(ui, Some(icon::PLAY), "Training", GREEN),
                            Phase::Paused => pill(ui, Some(icon::PAUSE), "Paused", AMBER),
                            Phase::Idle => pill(
                                ui,
                                None,
                                if v.config.enabled { "Armed" } else { "Off" },
                                if v.config.enabled { ACCENT } else { MUTED },
                            ),
                        }
                        if let Some(t) = info.max_temp() {
                            pill(ui, None, &format!("GPU {t:.0}°C"), temp_color(t, v.config.max_temp_c as f32));
                        }
                    });
                    ui.add(egui::Label::new(caption(format!("{} · {:.1} GPU hours so far", v.status, v.stats.hours()))).truncate());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(format!("{}  Open", icon::ARROW_RIGHT)).clicked() {
                        open = true;
                    }
                });
            });
        });
        if open {
            self.tab = Tab::Trainer;
        }
    }
}

fn local_minute() -> u16 {
    let t = crate::cmd::now_unix() + crate::cmd::local_offset_secs();
    (t.rem_euclid(86400) / 60) as u16
}

fn time_edit(ui: &mut Ui, minutes: &mut u16) {
    let mut h = u32::from(*minutes / 60 % 24);
    let mut m = u32::from(*minutes % 60);
    ui.add(egui::DragValue::new(&mut h).range(0..=23).custom_formatter(|v, _| format!("{v:02.0}")));
    ui.label(muted(":"));
    ui.add(egui::DragValue::new(&mut m).range(0..=59).custom_formatter(|v, _| format!("{v:02.0}")));
    *minutes = (h * 60 + m).min(1439) as u16;
}
