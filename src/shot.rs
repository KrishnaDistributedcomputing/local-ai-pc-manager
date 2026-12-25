//! Linux preview only: renders each page to a PNG so the UI can be reviewed without Windows.
//! Enabled by `TOOLBOX_SHOT_DIR=<dir>` (and usually `TOOLBOX_DEMO=1` for sample data).

#![forbid(unsafe_code)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, ScreenshotCallback, ViewportCommand};

use crate::{App, Tab};

const STEPS: &[(Tab, &str)] = &[
    (Tab::Dashboard, "dashboard"),
    (Tab::Processes, "processes"),
    (Tab::Processes, "processes-tree"),
    (Tab::Network, "network"),
    (Tab::Autoruns, "startup-entries"),
    (Tab::System, "system-monitor"),
    (Tab::Battery, "battery"),
    (Tab::Security, "security"),
    (Tab::Browsers, "browsers"),
    (Tab::Inventory, "inventory"),
    (Tab::Software, "software"),
    (Tab::Software, "software-uninstall"),
    (Tab::Duplicates, "duplicate-apps"),
    (Tab::Duplicates, "duplicate-apps-review"),
    (Tab::Duplicates, "duplicate-apps-run"),
    (Tab::Duplicates, "duplicate-apps-done"),
    (Tab::Patches, "patches"),
    (Tab::Services, "services"),
    (Tab::Events, "event-logs"),
    (Tab::Tasks, "scheduled-tasks"),
    (Tab::Reports, "reports"),
    (Tab::Agents, "agents"),
    (Tab::Agents, "agent-run"),
    (Tab::Agents, "agent-editor"),
    (Tab::AgentChat, "agent-chat-start"),
    (Tab::AgentChat, "agent-chat-setup"),
    (Tab::AgentChat, "agent-chat-stream"),
    (Tab::AgentChat, "agent-chat"),
    (Tab::AgentChat, "agent-chat-error"),
    (Tab::AgentChat, "explain-chat"),
    (Tab::AgentChat, "fix-it"),
    (Tab::AgentChat, "crash-analyzer"),
    (Tab::AgentChat, "silent-speak"),
    (Tab::Knowledge, "know-my-pc"),
    (Tab::AgentChat, "know-chat"),
    (Tab::AgentChat, "know-cloud"),
    (Tab::AgentSettings, "ai-settings"),
    (Tab::AgentSettings, "ai-settings-optional"),
    (Tab::LocalAi, "local-ai"),
    (Tab::LocalAi, "local-ai-training"),
    (Tab::Heal, "self-healing"),
    (Tab::Heal, "self-healing-fixed"),
    (Tab::Feedback, "feedback"),
    (Tab::Feedback, "feedback-rating"),
    (Tab::Dashboard, "how-it-works"),
    (Tab::Guide, "guide"),
    // v0.14.0
    (Tab::Visualize, "visualize"),
    (Tab::Memory, "memory"),
    (Tab::Memory, "memory-in-use"),
    (Tab::DiskUsage, "disk-usage"),
    (Tab::Find, "find-file-window"),
    (Tab::Trust, "trust-check"),
    (Tab::Processes, "process-live-graphs"),
    (Tab::System, "system-monitor-heatmap"),
    (Tab::Visualize, "visualize-dark"),
    (Tab::DiskUsage, "disk-usage-dark"),
    // v0.15.0: How it works panels with illustrations
    (Tab::Dashboard, "howto-dashboard"),
    (Tab::Processes, "howto-processes"),
    (Tab::DiskUsage, "howto-disk-usage"),
    (Tab::Memory, "howto-memory"),
    (Tab::Autoruns, "howto-startup"),
    (Tab::Security, "howto-security"),
    (Tab::Services, "howto-services"),
    (Tab::Events, "howto-event-logs"),
    (Tab::Tasks, "howto-scheduled-tasks"),
    (Tab::Network, "howto-network"),
    (Tab::Heal, "howto-self-healing"),
    (Tab::AgentChat, "howto-chat-with-pc"),
    (Tab::Battery, "howto-battery-none"),
    // v0.15.0: Settings page (Appearance and Text size)
    (Tab::Settings, "settings"),
];
const WARMUP: Duration = Duration::from_secs(14);
const SETTLE: Duration = Duration::from_millis(2200);

pub struct State {
    dir: PathBuf,
    started: Instant,
    step: usize,
    step_at: Option<Instant>,
    requested: bool,
    captured: Arc<Mutex<Option<Arc<ColorImage>>>>,
}

impl State {
    pub fn from_env() -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os("TOOLBOX_SHOT_DIR")?);
        std::fs::create_dir_all(&dir).ok()?;
        Some(Self { dir, started: Instant::now(), step: 0, step_at: None, requested: false, captured: Arc::default() })
    }
}

fn theme_dark(app: &mut App, ctx: &egui::Context) {
    let _ = app;
    crate::theme::set_preference(ctx, crate::theme::ThemePref::Dark);
    crate::theme::apply_theme(ctx);
}

impl App {
    pub(crate) fn drive_shots(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.shot.take() else { return };
        if st.step == 0 && !st.requested && st.started.elapsed() < Duration::from_millis(400) {
            let tall = (st.step < STEPS.len() && STEPS[st.step].1 == "process-live-graphs").then_some(1700.0);
            let w = std::env::var("TOOLBOX_SHOT_WIDTH").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1280.0);
            if let Some(h) = tall
                .filter(|_| std::env::var_os("TOOLBOX_SHOT_HEIGHT").is_none())
                .or_else(|| std::env::var("TOOLBOX_SHOT_HEIGHT").ok().and_then(|v| v.parse::<f32>().ok()))
            {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(w, h)));
            } else if w != 1280.0 {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(w, 800.0)));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if st.started.elapsed() >= WARMUP && st.step < STEPS.len() {
            if let Ok(only) = std::env::var("TOOLBOX_SHOT_ONLY") {
                let want: Vec<&str> = only.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
                if !want.is_empty() && !want.contains(&STEPS[st.step].1) {
                    st.step += 1;
                    st.step_at = None;
                    st.requested = false;
                    self.shot = Some(st);
                    ctx.request_repaint();
                    return;
                }
            }
            let (tab, name) = STEPS[st.step];
            if name == "process-live-graphs" {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(1500.0, 1750.0)));
            }
            let at = *st.step_at.get_or_insert_with(|| {
                self.tab = tab;
                if name != "software-uninstall" {
                    self.mgmt.confirm = None;
                }
                match tab {
                    Tab::Visualize | Tab::DiskUsage if name.ends_with("-dark") => {
                        theme_dark(self, ctx);
                    }
                    Tab::Find => {
                        self.sysx.file_text = r"C:\Users\demo\Documents\report.docx".to_owned();
                        self.sysx.file_done_for = Some(self.sysx.file_text.clone());
                        self.sysx.file_job.data = Some(Ok(crate::filelock::who_uses("demo").unwrap_or_default()));
                        self.sysx.picked = Some((
                            crate::winfind::Hit {
                                pid: 9880,
                                title: "main.rs - Visual Studio Code".into(),
                                class: "Chrome_WidgetWin_1".into(),
                                own: false,
                            },
                            "Code.exe".to_owned(),
                        ));
                    }
                    Tab::Memory if name == "memory-in-use" => self.sysx.mem_path = vec![1],
                    Tab::Memory => self.sysx.mem_path.clear(),
                    Tab::DiskUsage => {
                        if self.sysx.disk.data.is_none() {
                            self.sysx.disk_path_text = r"C:\Users\demo".to_owned();
                            self.sysx.disk.data = Some(Ok(crate::diskuse::demo(r"C:\Users\demo")));
                        }
                    }
                    Tab::Processes => {
                        self.select_process(14212);
                        self.insp.tree = name == "processes-tree";
                    }
                    Tab::Services => {
                        self.mgmt.svc_selected = Some("Spooler".to_owned());
                        self.mgmt.svc_start = crate::manage::StartType::Automatic;
                    }
                    Tab::Tasks => self.mgmt.task_selected = Some("\\SysHelperUpdate".to_owned()),
                    Tab::Reports => self.start_report_export(ctx),
                    Tab::Agents | Tab::AgentChat | Tab::AgentSettings => self.agents_shot_setup(name, ctx),
                    Tab::Duplicates => self.dupes_shot_setup(name, ctx),
                    Tab::Feedback => self.feedback_shot_setup(name, ctx),
                    Tab::Heal if name == "self-healing-fixed" => crate::heal_page::demo_all_good(&mut self.heal),
                    Tab::LocalAi if name == "local-ai-training" => self.ai_learn.target = Some(crate::ai_learn::AiSection::Training),
                    _ => {}
                }
                self.explain_open = name == "how-it-works" || name.starts_with("howto-");
                if name == "how-it-works" || name == "guide" {
                    self.status.clear();
                }
                Instant::now()
            });
            if tab == Tab::Events && self.mgmt.ev_selected.is_none() && self.mgmt.events.ok().is_some() {
                self.mgmt.ev_selected = Some(2);
            }
            let ready = self.agents_shot_ready(name, ctx)
                && self.know_shot_ready(name, ctx)
                && self.software_shot_ready(name, ctx)
                && self.feedback_shot_ready(name)
                // Startup entries check signatures, which can take longer than the settle time.
                && (tab != Tab::Autoruns || self.insp.autoruns.data.is_some() || at.elapsed() >= Duration::from_secs(30));
            let shot = st.captured.lock().ok().and_then(|mut g| g.take());
            if let Some(img) = shot {
                let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                let path = st.dir.join(format!("{name}.png"));
                if let Some(buf) = image::RgbaImage::from_raw(img.width() as u32, img.height() as u32, rgba) {
                    let _ = buf.save(&path);
                    eprintln!("saved {}", path.display());
                }
                st.step += 1;
                st.step_at = None;
                st.requested = false;
            } else if !st.requested && ready && at.elapsed() >= SETTLE {
                let slot = Arc::clone(&st.captured);
                let repaint = ctx.clone();
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(move |img| {
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(img);
                    }
                    repaint.request_repaint();
                })));
                st.requested = true;
            }
        } else if st.step >= STEPS.len() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.shot = Some(st);
    }
}
