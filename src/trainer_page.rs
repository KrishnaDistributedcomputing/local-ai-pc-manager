//! The GPU Trainer page: live GPU numbers, the idle-trainer controls, its log and its settings.
//! The work happens on the `gpu` and `trainer` threads; this file only shows state and turns
//! clicks into commands.

#![forbid(unsafe_code)]
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};

use crate::gpu::{Gpu, GpuStatus};
use crate::icons as icon;
use crate::manage::Job;
use crate::theme::{
    self, caption, card, ink, muted, notice, num, page_header, pill, primary_button, semi, ACCENT, AMBER, BORDER, GREEN, MUTED, RED, TEXT,
    VIOLET,
};
use crate::trainer::{self, Cmd, Mode, OnActivity, Phase, Trainer, TrainerConfig, View};
use crate::trainer_setup::{self, Detection, GpuFacts, Progress, Route};
use crate::{App, Tab};

pub struct TrainerUi {
    pub gpu: Arc<Gpu>,
    pub trainer: Trainer,
    draft: TrainerConfig,
    args_text: String,
    loaded: bool,
    /// "Advanced" (the manual fields) is shut until asked for.
    advanced_open: bool,
    /// What this PC has (GPU route, WSL, Python); looked up on a worker thread.
    detect: Job<Detection>,
    /// The one-click job: detect, write the job, build the command.
    setup: Job<(TrainerConfig, Route)>,
    /// The last run, read from the log file once so it shows after a restart.
    file_progress: Option<Progress>,
    confirm_open: bool,
    ack: bool,
    setup_pending: bool,
    msg: Option<(bool, String)>,
}

impl TrainerUi {
    pub fn new(ctx: &egui::Context) -> Self {
        if crate::llm::demo_mode() && std::env::var_os("TOOLBOX_TRAINER_FRESH").is_none() {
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
            advanced_open: false,
            detect: Job::new(),
            setup: Job::new(),
            file_progress: None,
            confirm_open: false,
            ack: false,
            setup_pending: false,
            msg: None,
        }
    }

    fn load_draft(&mut self, v: &View) {
        self.draft = v.config.clone();
        self.args_text = v.config.args.join("\n");
        self.loaded = true;
    }

    /// Progress of the current or last run: from this session's log, else from the log file.
    fn progress(&mut self, v: &View) -> Progress {
        let live = trainer_setup::parse_progress(v.log.iter().map(String::as_str));
        if live.seen_any() {
            return live;
        }
        self.file_progress
            .get_or_insert_with(|| {
                let lines = trainer_setup::log_tail(&trainer::log_path(), 256 * 1024);
                trainer_setup::parse_progress(lines.iter().map(String::as_str))
            })
            .clone()
    }

    /// Detect, write the bundled job and build its command, on a worker thread.
    fn start_one_click(&mut self, ctx: &egui::Context, v: &View, gpu: Option<GpuFacts>) {
        let base = v.config.clone();
        let cached = self.detect.ok().cloned();
        self.msg = None;
        self.setup_pending = true;
        self.setup.start(ctx, move || {
            let det = cached.unwrap_or_else(trainer_setup::probe);
            let report = trainer_setup::decide(gpu.as_ref(), &det);
            match report.route {
                Some(route) => trainer_setup::prepare(&route, &base).map(|c| (c, route)),
                None => Err(match report.fixes.first() {
                    Some(f) => format!("Not ready yet: {}. See the checklist above.", f.title),
                    None => "Not ready yet. See the checklist above.".to_owned(),
                }),
            }
        });
    }

    /// Applies a finished one-click setup: confirm exactly this command, save it, arm it, start.
    fn finish_one_click(&mut self) {
        self.setup.poll();
        if !self.setup_pending || self.setup.loading() {
            return;
        }
        let Some(r) = self.setup.data.take() else { return };
        self.setup_pending = false;
        match r {
            Err(e) => {
                self.msg = Some((false, e));
                self.detect.data = None; // look again, so the checklist shows what is true now
            }
            Ok((cfg, route)) => match trainer::confirm(&cfg).and_then(|()| trainer::save_config(&cfg)) {
                Ok(()) => {
                    self.msg = Some((
                        true,
                        format!("Set up with {}. Training starts now if conditions allow, otherwise when you are away.", route.label()),
                    ));
                    self.trainer.send(Cmd::SetConfig(Box::new(cfg)));
                    self.trainer.send(Cmd::Start);
                    self.loaded = false;
                    self.file_progress = None;
                }
                Err(e) => self.msg = Some((false, e)),
            },
        }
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

/// The GPU as the Windows driver reports it (name, total and free video memory).
pub(crate) fn gpu_facts(info: &crate::gpu::GpuInfo) -> Option<GpuFacts> {
    let s = info.samples.first().filter(|_| info.status == GpuStatus::Ok)?;
    let total = s.mem_total_mb?;
    Some(GpuFacts {
        name: s.name.clone(),
        total_mb: total.round() as u32,
        free_mb: s.mem_used_mb.map(|u| (total - u).max(0.0).round() as u32),
    })
}

/// Loss and time lines under the progress bar: only numbers that came from the log.
fn progress_detail(p: &Progress, running: bool) -> String {
    let mut parts = Vec::new();
    if let (Some(a), Some(b)) = (p.first_loss, p.loss) {
        parts.push(if p.step > 1 { format!("loss {a:.2} → {b:.2}") } else { format!("loss {b:.2}") });
    }
    if let Some(s) = p.sec_per_step {
        parts.push(format!("{s:.1} s per step"));
        if running {
            if let Some(e) = p.eta_secs() {
                parts.push(format!("about {} left", trainer::fmt_dur(e)));
            }
        } else if p.total > 0 {
            parts.push(format!(
                "a full run of {} steps takes about {}",
                p.total,
                trainer::fmt_dur((f64::from(s) * f64::from(p.total)).round() as u64)
            ));
        }
    }
    if let Some(v) = p.peak_vram_gb {
        parts.push(format!("peak video memory {v:.1} GB"));
    }
    if p.done {
        parts.push("finished".to_owned());
    }
    parts.join(" · ")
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
        self.trainer.detect.poll();
        self.trainer.finish_one_click();
        if v.phase == Phase::Idle && !self.trainer.setup.loading() {
            self.trainer.detect.ensure(ctx, trainer_setup::probe_job);
        }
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
        crate::usage_ui::usage_section(
            ui,
            &self.usage,
            &mut self.usage_range,
            &[crate::usage::Metric::Gpu, crate::usage::Metric::Vram],
            "trainer_usage",
        );
        ui.add_space(6.0);
        self.trainer_card(ui, ctx, &v, &info);
        ui.add_space(6.0);
        self.trainer_settings(ui, &v);
        self.trainer_confirm_dialog(ctx);
        ui.add_space(28.0);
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
                                    crate::theme::spinner(ui);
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

    fn trainer_card(&mut self, ui: &mut Ui, ctx: &egui::Context, v: &View, info: &crate::gpu::GpuInfo) {
        let mut cmd: Option<Cmd> = None;
        let mut toggle_auto: Option<bool> = None;
        let mut one_click = false;
        let mut redetect = false;
        let mut copy: Option<String> = None;
        let prog = self.trainer.progress(v);
        let gpu = gpu_facts(info);
        let report = self.trainer.detect.ok().map(|d| trainer_setup::decide(gpu.as_ref(), d));
        let busy = self.trainer.setup.loading();
        let probing = self.trainer.detect.loading();
        let need = u64::from(v.config.idle_minutes) * 60;
        let st = trainer_setup::status_line(&trainer_setup::StatusInput {
            running: v.phase != Phase::Idle,
            paused: v.phase == Phase::Paused,
            manual: v.mode == Mode::Manual,
            elevated: v.elevated,
            ready: v.confirmed && !v.config.program.is_empty(),
            enabled: v.config.enabled,
            idle_secs: v.idle_secs,
            idle_need_secs: need,
            on_ac: v.on_ac,
            ac_only: v.config.ac_only,
            last_error: v.last_result.as_ref().filter(|r| !r.0).map(|r| r.1.as_str()),
            progress: &prog,
        });
        card(ui, |ui| {
            // ---- title row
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
                        ui.label(theme::h2("Idle trainer").color(TEXT));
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
                    ui.label(caption("Trains a small model on your GPU only while you are away, and stops the moment you are back."));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match v.phase {
                    Phase::Idle => {
                        let can_start = v.confirmed && !v.elevated;
                        if primary_button(ui, can_start, format!("{}  Start now", icon::PLAY)).clicked() {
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
                });
            });
            if v.phase == Phase::Idle && !v.confirmed {
                ui.label(caption("“Start now” is off until you have set up a job: press “Set up and start (one click)” below."));
            }

            // ---- status line with one next action
            let tone = match st.tone {
                trainer_setup::Tone::Good => GREEN,
                trainer_setup::Tone::Info => ACCENT,
                trainer_setup::Tone::Warn => AMBER,
                trainer_setup::Tone::Bad => RED,
            };
            notice(ui, tone, |ui| {
                ui.add(egui::Label::new(RichText::new(&st.headline).size(15.0).family(theme::semibold_family()).color(TEXT)).wrap());
                ui.add(egui::Label::new(RichText::new(format!("Next: {}", st.next)).size(13.5).color(tone)).wrap());
            });
            if v.phase == Phase::Idle && v.config.enabled && v.status.starts_with("Waiting") && !v.elevated {
                let util = info.samples.iter().filter_map(|x| x.util).fold(None, |a: Option<f32>, u| Some(a.map_or(u, |m| m.max(u))));
                let battery_pct = self.battery.snapshot().reading.map(|b| b.percent);
                let lines = trainer::waiting_why(&v.config, v.idle_secs, util, info.max_temp(), v.on_ac, battery_pct);
                card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(semi("Why it is waiting"));
                    ui.label(caption(&v.status));
                    for l in &lines {
                        ui.add(egui::Label::new(muted(l)).wrap());
                    }
                });
            }

            // ---- one click
            if v.phase == Phase::Idle {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let label = if v.confirmed { "Set up again and start" } else { "Set up and start (one click)" };
                    let b = egui::Button::new(
                        RichText::new(format!("{}  {label}", icon::PLAY_CIRCLE))
                            .size(16.0)
                            .color(Color32::WHITE)
                            .family(theme::semibold_family()),
                    )
                    .fill(ACCENT.gamma_multiply(0.95))
                    .min_size(egui::vec2(300.0, 44.0));
                    if ui.add_enabled(!busy && !v.elevated, b).clicked() {
                        one_click = true;
                    }
                    if busy {
                        crate::theme::spinner(ui);
                        ui.label(muted("Setting up…"));
                    } else if probing {
                        crate::theme::spinner(ui);
                        ui.label(muted("Checking this PC…"));
                    } else if ui.button(format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                        redetect = true;
                    }
                });
                if v.elevated {
                    ui.label(caption("Disabled: close this app and open it normally first."));
                }
                ui.add(egui::Label::new(caption("It checks this PC, writes a small QLoRA job (Qwen2.5-0.5B, 4 GB-friendly, resumes from checkpoints), saves exactly that command as confirmed, turns on “Run by itself when I am away” and starts. The first run downloads about 3 to 5 GB of Python packages and the 1 GB model, once. Runs as you, never as administrator, below normal priority; stops when you come back, on heat or on battery.")).wrap());
                if let Some((ok, m)) = &self.trainer.msg {
                    ui.add(egui::Label::new(RichText::new(m).color(if *ok { GREEN } else { RED })).wrap());
                }

                // ---- what was found
                ui.add_space(4.0);
                ui.label(semi("What I found on this PC").color(TEXT));
                match &report {
                    None => {
                        ui.horizontal(|ui| {
                            crate::theme::spinner(ui);
                            ui.label(muted("Looking for your GPU, WSL2 and Python…"));
                        });
                    }
                    Some(r) => {
                        for it in &r.items {
                            let (mark, col) = match it.state {
                                trainer_setup::ItemState::Ok => (icon::CHECK_CIRCLE, GREEN),
                                trainer_setup::ItemState::Warn => (icon::WARNING, AMBER),
                                trainer_setup::ItemState::Missing => (icon::X_CIRCLE, RED),
                                trainer_setup::ItemState::Info => (icon::INFO, MUTED),
                            };
                            theme::check_row(ui, mark, col, &it.label, &it.detail);
                        }
                        match &r.route {
                            Some(route) => {
                                ui.label(
                                    RichText::new(format!("{}  Will use: {}", icon::CHECK, route.label()))
                                        .color(GREEN)
                                        .family(theme::semibold_family()),
                                );
                            }
                            None => {
                                for (n, f) in r.fixes.iter().enumerate() {
                                    notice(ui, AMBER, |ui| {
                                        ui.label(
                                            RichText::new(format!("{}  {}", if n == 0 { "Fix" } else { "Or" }, f.title))
                                                .color(AMBER)
                                                .family(theme::semibold_family()),
                                        );
                                        for (i, step) in f.steps.iter().enumerate() {
                                            ui.add(
                                                egui::Label::new(RichText::new(format!("{}. {step}", i + 1)).color(TEXT).size(13.0)).wrap(),
                                            );
                                        }
                                        if let Some(c) = &f.command {
                                            ui.horizontal(|ui| {
                                                ui.label(num(c));
                                                if ui.small_button(format!("{}  Copy command", icon::COPY)).clicked() {
                                                    copy = Some(c.clone());
                                                }
                                            });
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
            }

            ui.separator();
            // ---- the conditions, in plain words
            ui.horizontal_wrapped(|ui| {
                let idle_ok = v.idle_secs >= need;
                let (text, col) = if !v.config.enabled {
                    (format!("Away from PC {}", trainer::fmt_dur(v.idle_secs)), MUTED)
                } else if idle_ok {
                    (format!("Away {} · training can run", trainer::fmt_dur(v.idle_secs)), GREEN)
                } else if v.idle_secs < 5 {
                    (format!("Active now · trains after {} min away", v.config.idle_minutes), AMBER)
                } else {
                    (format!("Away {} · trains after {} min", trainer::fmt_dur(v.idle_secs), v.config.idle_minutes), AMBER)
                };
                pill(ui, Some(icon::CLOCK_COUNTER_CLOCKWISE), &text, col);
                match v.on_ac {
                    Some(true) => pill(ui, Some(icon::POWER), "On AC power", GREEN),
                    Some(false) => pill(
                        ui,
                        Some(icon::POWER),
                        if v.config.ac_only { "On battery · training waits" } else { "On battery" },
                        if v.config.ac_only { AMBER } else { MUTED },
                    ),
                    None => pill(ui, Some(icon::POWER), "Power source unknown", MUTED),
                }
                if let Some(t) = info.max_temp() {
                    pill(
                        ui,
                        Some(icon::CIRCUITRY),
                        &format!("GPU {t:.0}°C (stops at {})", v.config.max_temp_c),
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
            ui.horizontal_wrapped(|ui| {
                let mut auto = v.config.enabled;
                let enabled = v.confirmed && !v.config.program.is_empty();
                if ui.add_enabled(enabled, egui::Checkbox::new(&mut auto, ink("Run by itself when I am away"))).changed() {
                    toggle_auto = Some(auto);
                }
                if !enabled {
                    ui.label(RichText::new("Needs a job first: press “Set up and start (one click)”.").size(12.5).color(AMBER));
                } else {
                    ui.label(caption("The app must be open (it can be minimised)."));
                }
            });

            // ---- real numbers from the training log
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let s = &v.stats;
                ui.label(semi(format!("{:.1} GPU hours", s.hours())).color(TEXT));
                ui.label(
                    RichText::new(if s.runs == 0 {
                        "so far: no run has started yet".to_owned()
                    } else {
                        format!("trained in {} run(s)", s.runs)
                    })
                    .color(MUTED),
                );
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
            if prog.total > 0 {
                let frac = (prog.step as f32 / prog.total as f32).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac).text(RichText::new(format!("step {} of {}", prog.step, prog.total)).color(Color32::WHITE)),
                );
                ui.add(egui::Label::new(RichText::new(progress_detail(&prog, v.phase != Phase::Idle)).size(13.0).color(TEXT)).wrap());
            } else if v.phase == Phase::Idle {
                ui.label(caption("Time per run is measured from the first real training steps; there is nothing to show before then."));
            }

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(semi("Log").color(TEXT));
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
        if let Some(c) = copy {
            ctx.copy_text(c.clone());
            self.status = format!("Copied: {c}");
        }
        if redetect {
            self.trainer.detect.data = None;
        }
        if one_click {
            self.trainer.start_one_click(ctx, v, gpu);
        }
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

    /// The manual fields, for people who bring their own program. Collapsed by default.
    fn trainer_settings(&mut self, ui: &mut Ui, v: &View) {
        let t = &mut self.trainer;
        let mut save = false;
        card(ui, |ui| {
            theme::disclosure(ui, &mut t.advanced_open, &format!("{}  Advanced: run your own program", icon::GEAR_SIX));
            if !t.advanced_open {
                ui.label(caption(
                    "Program, arguments, working folder, idle time, temperature limit and allowed hours. Not needed for the one-click job.",
                ));
                return;
            }
            if !v.confirmed && !v.config.program.is_empty() {
                notice(ui, AMBER, |ui| {
                    ui.label(
                        RichText::new("This command has not been confirmed yet (or it changed). Press Save and review it.").color(AMBER),
                    );
                });
            }
            if let Some(e) = &v.config_error {
                ui.label(RichText::new(e).color(AMBER));
            }
            ui.add(
                egui::Label::new(caption("What to run. It is started directly, with these arguments, as you (never as administrator)."))
                    .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Start from:"));
                for (name, prog, args, _) in trainer::PRESETS {
                    if ui.small_button(*name).clicked() {
                        t.draft.program = (*prog).to_owned();
                        t.args_text = args.join("\n");
                    }
                }
            });
            if let Some((_, _, _, note)) = trainer::PRESETS.iter().find(|(_, p, a, _)| *p == t.draft.program && a.join("\n") == t.args_text)
            {
                ui.add(egui::Label::new(caption(*note)).wrap());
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
                ui.checkbox(&mut t.draft.ac_only, ink("Only on AC power (stop if unplugged)"));
                ui.end_row();
                ui.label(muted("GPU temperature"));
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut t.draft.max_temp_c).range(50..=95).suffix(" °C"));
                    ui.label(caption("stop above this; start again only 5 °C below"));
                });
                ui.end_row();
                ui.label(muted("Allowed hours"));
                ui.vertical(|ui| {
                    ui.checkbox(&mut t.draft.window_enabled, ink("Only between these times"));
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
                        ui.radio_value(&mut t.draft.on_activity, OnActivity::Stop, ink("Stop it"));
                        ui.radio_value(&mut t.draft.on_activity, OnActivity::Pause, ink("Pause it, resume when I leave"));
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
            ui.add_space(4.0);
            ui.add(egui::Label::new(caption(format!("Your own training data for the one-click job: put my-data.jsonl in {} (one JSON object per line). Settings such as max_steps go in my-settings.json there.", trainer_setup::default_job_dir().display()))).wrap());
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
            "trainer-settings" => self.trainer.advanced_open = true,
            "trainer-confirm" => {
                self.trainer.advanced_open = true;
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
            "trainer-setup" | "trainer-settings" | "trainer-confirm" => {
                self.trainer.gpu.snapshot().history.len() >= 3 && self.trainer.detect.ok().is_some()
            }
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
