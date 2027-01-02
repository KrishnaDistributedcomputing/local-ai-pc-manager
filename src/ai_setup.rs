//! "Get a local model ready" in one place: the readiness check shown at the top of Chat and on Models,
//! with one button for whatever is missing (start Ollama, download a model, get Ollama).
//!
//! Nothing here runs an installer or asks for administrator rights. Starting Ollama runs the copy
//! installed in its usual per-user or per-machine folder (the same fix Self-healing uses), and a
//! model is downloaded only by asking the Ollama server on this PC (`/api/pull`).

#![forbid(unsafe_code)]
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText, Ui};

use crate::icons as icon;
use crate::llm::{self, Detected, PullProgress, Settings};
use crate::manage::Job;
use crate::theme::{self, caption, muted, notice, primary_button, semi, AMBER, GREEN, RED, TEXT};
use crate::App;

/// The model the one-click download fetches: small enough for a 4 GB graphics card or a CPU.
pub const STARTER_MODEL: &str = "llama3.2:3b";
pub const STARTER_SIZE: &str = "2.0 GB";
const OLLAMA_DOWNLOAD: &str = "https://ollama.com/download";

/// What is missing before Chat can answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    /// Still looking for models.
    Checking,
    /// At least one model can answer.
    Ready,
    /// No model anywhere and Ollama is not installed.
    NotInstalled,
    /// Ollama is installed but not answering.
    Stopped,
    /// Ollama answers but has no chat model.
    NoModel,
}

/// `installed`: Ollama is present in its usual folder.
pub fn readiness(detected: Option<&Detected>, settings: &Settings, installed: bool) -> Readiness {
    let Some(d) = detected else { return Readiness::Checking };
    if !d.options(settings).is_empty() {
        return Readiness::Ready;
    }
    match &d.ollama {
        Err(_) if installed => Readiness::Stopped,
        Err(_) => Readiness::NotInstalled,
        Ok(_) => Readiness::NoModel,
    }
}

#[derive(Default)]
pub struct Setup {
    pub start: Job<String>,
    pub pull: Job<String>,
    pub prog: Arc<Mutex<PullProgress>>,
    pub pull_started: Option<Instant>,
    /// The last result, shown under the buttons (ok, text).
    pub msg: Option<(bool, String)>,
    /// Ask the last question again once a model is ready (set by a fix button in Chat).
    pub retry_when_ready: bool,
    /// Screenshots only: pretend Ollama is (not) installed.
    pub shot_installed: Option<bool>,
}

impl Setup {
    pub fn busy(&self) -> bool {
        self.start.loading() || self.pull.loading()
    }

    fn installed(&self) -> bool {
        self.shot_installed.unwrap_or_else(|| crate::heal_ops::ollama_installed().is_some())
    }
}

impl App {
    /// Starts Ollama from its install folder, then looks for models again.
    pub(crate) fn ai_start_ollama(&mut self, ctx: &egui::Context, retry: bool) {
        let s = &mut self.agents.chat.setup;
        if s.busy() {
            return;
        }
        s.msg = None;
        s.retry_when_ready |= retry;
        s.start.start(ctx, || {
            if llm::demo_mode() {
                std::thread::sleep(Duration::from_millis(800));
                return Ok("Ollama is running".to_owned());
            }
            crate::heal_ops::start_ollama().map(|_| "Ollama is running".to_owned()).map_err(|e| match e {
                crate::heal::FixError::NeedsAdmin(m) | crate::heal::FixError::Failed(m) => m,
            })
        });
    }

    /// Asks the Ollama on this PC to download `model`, with progress.
    pub(crate) fn ai_pull_model(&mut self, ctx: &egui::Context, model: &str, retry: bool) {
        let o = self.agents.settings.ollama.clone();
        let s = &mut self.agents.chat.setup;
        if s.busy() {
            return;
        }
        s.msg = None;
        s.retry_when_ready |= retry;
        s.pull_started = Some(Instant::now());
        let prog = Arc::clone(&s.prog);
        let m = model.to_owned();
        s.pull.start(ctx, move || llm::ollama_pull_stream(&o, &m, &prog));
    }

    /// Takes finished start/download jobs and looks for models again when one succeeded.
    pub(crate) fn ai_setup_poll(&mut self, ctx: &egui::Context) {
        let s = &mut self.agents.chat.setup;
        s.start.poll();
        s.pull.poll();
        let mut redetect = false;
        if !s.start.loading() {
            if let Some(r) = s.start.data.take() {
                redetect = r.is_ok();
                s.msg = Some(match r {
                    Ok(m) => (true, format!("{m}. Looking for models…")),
                    Err(e) => (false, format!("Could not start Ollama: {e}. Open it from the Start menu, then press Check again.")),
                });
            }
        }
        if !s.pull.loading() {
            if let Some(r) = s.pull.data.take() {
                s.pull_started = None;
                redetect |= r.is_ok();
                s.msg = Some(match r {
                    Ok(m) => (true, format!("{m}. You can ask now.")),
                    Err(e) => (false, format!("The download did not finish: {e}")),
                });
            }
        }
        if s.busy() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let failed = s.msg.as_ref().is_some_and(|(ok, _)| !ok);
        if failed {
            s.retry_when_ready = false;
        }
        if redetect {
            self.agents.ensure_detected(ctx, true);
        }
    }

    /// The readiness card. Draws nothing and returns `Ready` when a model can answer.
    pub(crate) fn ai_setup_card(&mut self, ui: &mut Ui, ctx: &egui::Context) -> Readiness {
        let settings = self.agents.settings.clone();
        let installed = self.agents.chat.setup.installed();
        let state = readiness(self.agents.detected.as_ref(), &settings, installed);
        let (busy, pulling) = (self.agents.chat.setup.busy(), self.agents.chat.setup.pull.loading());
        let msg = self.agents.chat.setup.msg.clone();
        if state == Readiness::Ready {
            if let Some((true, m)) = &msg {
                ui.label(RichText::new(format!("{}  {m}", icon::CHECK_CIRCLE)).color(GREEN()).size(13.0));
            }
            return state;
        }
        if state == Readiness::Checking {
            return state;
        }
        let mut start = false;
        let mut pull = false;
        let mut get = false;
        let mut providers = false;
        let mut check = false;
        notice(ui, AMBER(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let (title, text) = match state {
                Readiness::Stopped => (
                    "Ollama is installed but not running",
                    "Ollama is the free engine that runs models on this PC. Start it and you can ask right away.",
                ),
                Readiness::NoModel => (
                    "One step left: download a model",
                    "Ollama is running but has no model to answer with. The recommended one is small, free and works on a 4 GB graphics card or the processor.",
                ),
                _ => (
                    "Set up a local model (Ollama) — free, about 5 minutes",
                    "Install Ollama, the free engine that runs models on this PC. Come back here and press Check again; the app downloads a model for you.",
                ),
            };
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::SPARKLE, AMBER(), 32.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(semi(title).size(15.0).color(TEXT()));
                    ui.add(egui::Label::new(muted(text)).wrap());
                });
            });
            if pulling {
                let p = self.agents.chat.setup.prog.lock().map(|g| g.clone()).unwrap_or_default();
                let secs = self.agents.chat.setup.pull_started.map_or(0, |t| t.elapsed().as_secs());
                let frac = p.fraction().unwrap_or(0.0);
                ui.add(egui::ProgressBar::new(frac).show_percentage().desired_width(ui.available_width().min(520.0)));
                ui.label(caption(format!(
                    "Downloading {STARTER_MODEL} · {} · {secs} s. You can keep using the app.",
                    if p.status.is_empty() { "starting" } else { p.status.as_str() }
                )));
            } else {
                ui.horizontal_wrapped(|ui| {
                    match state {
                        Readiness::Stopped => {
                            if primary_button(ui, !busy, format!("{}  Start Ollama", icon::PLAY)).clicked() {
                                start = true;
                            }
                        }
                        Readiness::NoModel => {
                            if primary_button(ui, !busy, format!("{}  Download {STARTER_MODEL} ({STARTER_SIZE})", icon::DOWNLOAD_SIMPLE))
                                .on_hover_text(
                                    "Asks Ollama on this PC to download the model (the same as: ollama pull). Nothing else is installed.",
                                )
                                .clicked()
                            {
                                pull = true;
                            }
                        }
                        _ => {
                            if primary_button(ui, true, format!("{}  Get Ollama (ollama.com)", icon::ARROW_SQUARE_OUT)).clicked() {
                                get = true;
                            }
                        }
                    }
                    if busy {
                        crate::theme::spinner(ui);
                        ui.label(caption("Starting Ollama…"));
                    } else if ui.button(format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                        check = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Use a cloud model instead").clicked() {
                            providers = true;
                        }
                    });
                });
            }
            if let Some((ok, m)) = &msg {
                ui.add(egui::Label::new(RichText::new(m).color(if *ok { GREEN() } else { RED() }).size(13.0)).wrap());
            }
        });
        if start {
            self.ai_start_ollama(ctx, false);
        }
        if pull {
            self.ai_pull_model(ctx, STARTER_MODEL, false);
        }
        if get {
            self.status = match crate::cmd::open_uri(OLLAMA_DOWNLOAD) {
                Ok(()) => "Opened ollama.com in your browser. Install it, then press Check again.".to_owned(),
                Err(e) => e,
            };
        }
        if check {
            self.agents.chat.setup.msg = None;
            self.agents.ensure_detected(ctx, true);
        }
        if providers {
            self.tab = crate::Tab::AgentSettings;
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::copilot;

    fn det(ollama: Result<Vec<String>, String>) -> Detected {
        Detected { copilot: copilot::Status::NotFound, ollama, openai: Err("no key".into()) }
    }

    #[test]
    fn readiness_names_the_one_missing_step() {
        let s = Settings::default();
        assert_eq!(readiness(None, &s, true), Readiness::Checking);
        assert_eq!(readiness(Some(&det(Err("refused".into()))), &s, false), Readiness::NotInstalled);
        assert_eq!(readiness(Some(&det(Err("refused".into()))), &s, true), Readiness::Stopped);
        assert_eq!(readiness(Some(&det(Ok(vec![]))), &s, true), Readiness::NoModel);
        // an embedding model alone cannot chat
        assert_eq!(readiness(Some(&det(Ok(vec!["nomic-embed-text:latest".into()]))), &s, true), Readiness::NoModel);
        assert_eq!(readiness(Some(&det(Ok(vec!["llama3.2:3b".into()]))), &s, true), Readiness::Ready);
    }

    #[test]
    fn the_starter_model_is_a_valid_name() {
        assert!(llm::valid_model(STARTER_MODEL));
    }
}
