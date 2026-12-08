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
    (Tab::Trainer, "trainer-setup"),
    (Tab::Trainer, "trainer"),
    (Tab::Trainer, "trainer-settings"),
    (Tab::Trainer, "trainer-confirm"),
    (Tab::Heal, "self-healing"),
    (Tab::Heal, "self-healing-fixed"),
    (Tab::Feedback, "feedback"),
    (Tab::Feedback, "feedback-rating"),
    (Tab::Dashboard, "how-it-works"),
    (Tab::Guide, "guide"),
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

impl App {
    pub(crate) fn drive_shots(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.shot.take() else { return };
        if st.step == 0 && !st.requested && st.started.elapsed() < Duration::from_millis(400) {
            if let Some(h) = std::env::var("TOOLBOX_SHOT_HEIGHT").ok().and_then(|v| v.parse::<f32>().ok()) {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(1280.0, h)));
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
            let at = *st.step_at.get_or_insert_with(|| {
                self.tab = tab;
                if name != "software-uninstall" {
                    self.mgmt.confirm = None;
                }
                match tab {
                    Tab::Processes => self.select_process(14212),
                    Tab::Services => {
                        self.mgmt.svc_selected = Some("Spooler".to_owned());
                        self.mgmt.svc_start = crate::manage::StartType::Automatic;
                    }
                    Tab::Tasks => self.mgmt.task_selected = Some("\\SysHelperUpdate".to_owned()),
                    Tab::Reports => self.start_report_export(ctx),
                    Tab::Agents | Tab::AgentChat | Tab::AgentSettings => self.agents_shot_setup(name, ctx),
                    Tab::Trainer => self.trainer_shot_setup(name),
                    Tab::Duplicates => self.dupes_shot_setup(name, ctx),
                    Tab::Feedback => self.feedback_shot_setup(name, ctx),
                    Tab::Heal if name == "self-healing-fixed" => crate::heal_page::demo_all_good(&mut self.heal),
                    Tab::LocalAi if name == "local-ai-training" => self.ai_learn.target = Some(crate::ai_learn::AiSection::Training),
                    _ => {}
                }
                self.explain_open = name == "how-it-works";
                if name == "how-it-works" || name == "guide" {
                    self.status.clear();
                }
                Instant::now()
            });
            if tab == Tab::Events && self.mgmt.ev_selected.is_none() && self.mgmt.events.ok().is_some() {
                self.mgmt.ev_selected = Some(2);
            }
            let ready = self.agents_shot_ready(name, ctx)
                && self.trainer_shot_ready(name)
                && self.know_shot_ready(name, ctx)
                && self.software_shot_ready(name, ctx)
                && self.feedback_shot_ready(name);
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
