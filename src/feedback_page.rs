//! The *Feedback & issues* page (v0.9.6) and the glue that lets error boxes open it with the
//! problem filled in. The text, link and file logic is in `feedback.rs` (tested there); this file
//! draws the form and turns clicks into those calls. Nothing here uses the network: *Send* hands a
//! GitHub link to the system browser, and the owner presses Submit on GitHub.

#![forbid(unsafe_code)]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText, Ui};

use crate::agents::Redactor;
use crate::feedback::{self, Draft, Kind, Prefill};
use crate::icons as icon;
use crate::manage::{imp, Inventory};
use crate::theme::{self, caption, card, h2, ink, muted, notice, page_header, primary_button, semi, AMBER, FAINT, GREEN, MUTED, RED};
use crate::{App, Tab};

/// The draft is written this long after the last change.
const AUTOSAVE_AFTER: Duration = Duration::from_millis(900);

pub struct FeedbackUi {
    pub draft: Draft,
    /// The last draft that was written to disk.
    saved: Draft,
    dirty_at: Option<Instant>,
    /// The page the owner was on when they opened this one.
    pub from_page: String,
    msg: Option<(bool, String)>,
    /// Waiting for the inventory (Windows version, CPU, GPU) before the details can be built.
    pub inv_wait: bool,
    saved_path: Option<PathBuf>,
}

impl FeedbackUi {
    pub fn new() -> Self {
        let draft = feedback::load_draft();
        Self {
            saved: draft.clone(),
            draft,
            dirty_at: None,
            from_page: "Dashboard".to_owned(),
            msg: None,
            inv_wait: false,
            saved_path: None,
        }
    }
}

fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Bug => icon::WARNING,
        Kind::Idea => icon::LIGHTBULB,
        Kind::Question => icon::QUESTION,
        Kind::Feedback => icon::CHAT_CIRCLE_DOTS,
    }
}

impl App {
    fn feedback_page_name(&self) -> String {
        crate::guide::for_tab(self.tab).title.to_owned()
    }

    /// Opens the page from an error box or the sidebar's "Report a problem": the form keeps what
    /// the owner already typed, takes the message as context, and starts as a Bug report when empty.
    pub(crate) fn open_feedback(&mut self, ctx: &egui::Context, p: Option<Prefill>) {
        if self.tab != Tab::Feedback {
            self.feedback.from_page = self.feedback_page_name();
        }
        if let Some(p) = p {
            let fb = &mut self.feedback;
            if fb.draft.is_blank() {
                fb.draft.kind = Kind::Bug;
                if fb.draft.title.trim().is_empty() {
                    fb.draft.title = p.title.chars().take(feedback::TITLE_MAX).collect();
                }
            }
            fb.draft.context = format!("Shown on the {} page: {}", fb.from_page, p.context).chars().take(feedback::CONTEXT_MAX).collect();
            fb.msg = None;
        }
        self.tab = Tab::Feedback;
        self.feedback_details_wanted(ctx);
    }

    /// The page was opened from the sidebar (`from_page` is already set).
    pub(crate) fn feedback_entered(&mut self, ctx: &egui::Context) {
        self.feedback.msg = None;
        self.feedback_details_wanted(ctx);
    }

    /// Reads the inventory if needed and rebuilds the details when they are on and not edited by hand.
    fn feedback_details_wanted(&mut self, ctx: &egui::Context) {
        if !self.feedback.draft.include_details || self.feedback.draft.details_edited {
            return;
        }
        self.mgmt.inventory.ensure(ctx, imp::load_inventory);
        if self.mgmt.inventory.loading() || self.mgmt.inventory.ok().is_none() && self.mgmt.inventory.err().is_none() {
            self.feedback.inv_wait = true;
        } else {
            self.rebuild_feedback_details();
        }
    }

    fn feedback_details_input(&self) -> feedback::DetailsInput {
        let inv: Option<&Inventory> = self.mgmt.inventory.ok();
        let windows = inv.and_then(|i| {
            let get = |k: &str| Inventory::get(&i.os, k).filter(|v| !v.trim().is_empty());
            let edition = get("Edition")?;
            let mut s = edition.to_owned();
            if let Some(v) = get("Version") {
                s.push(' ');
                s.push_str(v);
            }
            if let Some(b) = get("Build") {
                s.push_str(&format!(" (build {b})"));
            }
            Some(s)
        });
        let cpu = inv.and_then(|i| {
            let m = Inventory::get(&i.cpu, "Model")?;
            Some(match Inventory::get(&i.cpu, "Cores / threads") {
                Some(c) => format!("{m}, {c} cores / threads"),
                None => m.to_owned(),
            })
        });
        let gpus = inv.map(|i| i.gpus.iter().map(|g| (g.name.clone(), g.vram, g.driver.clone())).collect()).unwrap_or_default();
        let settings = &self.agents.settings;
        let kind = settings.default_provider;
        let heal_lines = {
            let ev = &self.heal.engine.events;
            let skip = ev.len().saturating_sub(feedback::HEAL_LINES);
            ev.iter().skip(skip).map(|e| feedback::heal_line(&crate::cmd::local_stamp(e.at), e.kind.id(), e.check.id(), &e.text)).collect()
        };
        feedback::DetailsInput {
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            windows,
            cpu,
            ram_bytes: self.sampler.mem_total,
            gpus,
            page: self.feedback.from_page.clone(),
            provider: kind.label_short().to_owned(),
            model: settings.model_for(kind).to_owned(),
            cloud: settings.is_cloud(kind),
            heal_lines,
        }
    }

    pub(crate) fn rebuild_feedback_details(&mut self) {
        let text = feedback::build_details(&self.feedback_details_input());
        self.feedback.draft.details = text;
        self.feedback.draft.details_edited = false;
        self.feedback.inv_wait = false;
    }

    /// Every frame: act on "Report a problem" requests, finish waiting for the inventory, autosave.
    pub(crate) fn feedback_tick(&mut self, ctx: &egui::Context) {
        if let Some(p) = feedback::take_request(ctx) {
            self.open_feedback(ctx, Some(p));
        }
        if self.feedback.inv_wait && (self.mgmt.inventory.ok().is_some() || self.mgmt.inventory.err().is_some()) {
            self.rebuild_feedback_details();
        }
        let fb = &mut self.feedback;
        if fb.draft != fb.saved {
            let since = *fb.dirty_at.get_or_insert_with(Instant::now);
            if since.elapsed() >= AUTOSAVE_AFTER {
                if !crate::llm::demo_mode() || std::env::var_os("TOOLBOX_CONFIG_DIR").is_some() {
                    let _ = feedback::save_draft(&fb.draft);
                }
                fb.saved = fb.draft.clone();
                fb.dirty_at = None;
            } else {
                ctx.request_repaint_after(AUTOSAVE_AFTER);
            }
        }
    }

    pub(crate) fn feedback_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 14.0;
        page_header(ui, icon::LIGHTBULB, "Feedback & issues", "Tell us what broke, what you would like, or what you think", |_| {});

        notice(ui, AMBER(), |ui| {
            ui.label(semi("Beta software").color(AMBER()));
            ui.label(ink("This app is in active development. Bugs are expected, so a report helps a lot."));
            ui.label(caption("Nothing is sent from this app. You read the text first, then “Send” opens a GitHub page in your browser and you press Submit there (a free GitHub account is needed). You can also copy the text or save it to a file."));
        });

        let red = Redactor::for_this_pc();
        let version = env!("CARGO_PKG_VERSION");
        let mut rebuild = false;
        let mut toggled_on = false;
        let mut clear = false;
        let mut kind_changed = false;
        {
            let fb = &mut self.feedback;
            card(ui, |ui| {
                ui.label(h2("What is it about?"));
                ui.horizontal_wrapped(|ui| {
                    for k in Kind::ALL {
                        let on = fb.draft.kind == k;
                        let label = RichText::new(format!("{}  {}", kind_icon(k), k.label())).size(14.0);
                        if ui.selectable_label(on, label).clicked() && !on {
                            fb.draft.kind = k;
                            kind_changed = true;
                        }
                    }
                });
                ui.label(caption(match fb.draft.kind {
                    Kind::Bug => "Something does not work, looks wrong, or crashed.",
                    Kind::Idea => "A feature or change you would like.",
                    Kind::Question => "You are not sure how something works.",
                    Kind::Feedback => "What you think, good or bad.",
                }));
                ui.add_space(4.0);
                ui.label(semi("Title"));
                ui.add(
                    egui::TextEdit::singleline(&mut fb.draft.title)
                        .hint_text("A short summary, for example: Software list is empty after Refresh")
                        .char_limit(feedback::TITLE_MAX)
                        .desired_width(f32::INFINITY),
                );
                ui.label(semi(fb.draft.kind.text_heading()));
                ui.add(
                    egui::TextEdit::multiline(&mut fb.draft.description)
                        .hint_text(match fb.draft.kind {
                            Kind::Bug => "What did you expect, and what happened instead? Any message you saw?",
                            Kind::Idea => "What would you like it to do, and why would it help?",
                            Kind::Question => "What are you trying to do?",
                            Kind::Feedback => "What works well, and what does not?",
                        })
                        .char_limit(feedback::TEXT_MAX)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
                if fb.draft.kind == Kind::Bug {
                    ui.label(semi("Steps to reproduce"));
                    ui.add(
                        egui::TextEdit::multiline(&mut fb.draft.steps)
                            .hint_text("1. Open …\n2. Click …\n3. See …")
                            .char_limit(feedback::STEPS_MAX)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                }
                if fb.draft.kind == Kind::Feedback {
                    ui.horizontal(|ui| {
                        ui.label(semi("Rating (optional)"));
                        for n in 1..=5u8 {
                            let on = n <= fb.draft.rating;
                            let star = RichText::new(icon::STAR).size(22.0).color(if on { AMBER() } else { FAINT() });
                            if ui.add(egui::Button::new(star).frame(false)).on_hover_text(format!("{n} of 5")).clicked() {
                                fb.draft.rating = if fb.draft.rating == n { 0 } else { n };
                            }
                        }
                        ui.label(caption(if fb.draft.rating == 0 {
                            "1 = poor, 5 = great. Click the same star again to clear.".to_owned()
                        } else {
                            format!("{} / 5", fb.draft.rating)
                        }));
                    });
                }
            });

            card(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut fb.draft.include_details, ink("Include system details")).changed() && fb.draft.include_details {
                        toggled_on = true;
                    }
                });
                ui.label(caption("App version, Windows version and build, CPU, memory, graphics card and video memory, the page you were on, which AI provider and model name is chosen, and the last self-healing log lines. Off by default. Names, paths, e-mail, IP and MAC addresses are replaced automatically."));
                if fb.draft.include_details {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(semi("Preview (you can edit it)"));
                        if fb.draft.details_edited {
                            theme::pill(ui, None, "edited by you", AMBER());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(format!("{}  Rebuild from this PC", icon::ARROWS_CLOCKWISE)).clicked() {
                                rebuild = true;
                            }
                        });
                    });
                    if fb.inv_wait {
                        ui.horizontal(|ui| {
                            crate::theme::spinner_sized(ui, 14.0);
                            ui.label(caption("Reading the hardware details from Windows…"));
                        });
                    }
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut fb.draft.details)
                            .font(egui::TextStyle::Monospace)
                            .char_limit(feedback::DETAILS_MAX)
                            .desired_rows(10)
                            .desired_width(f32::INFINITY),
                    );
                    if r.changed() {
                        fb.draft.details_edited = true;
                    }
                }
            });
        }
        if kind_changed {
            self.feedback.draft.clamp();
        }
        if toggled_on || rebuild {
            if rebuild {
                self.feedback.draft.details_edited = false;
            }
            self.feedback.draft.include_details = true;
            self.feedback.msg = None;
            self.feedback_details_wanted(ctx);
        }

        // The report exactly as it will be sent, copied or saved.
        let d = self.feedback.draft.clone();
        let title = feedback::full_title(d.kind, &d.title, &red);
        let body = feedback::build_body(&d, version, &red);
        let link = feedback::issue_link(d.kind, &title, &body);
        let missing = d.missing();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(h2("Preview of the report"));
                theme::pill(ui, None, d.kind.github_label(), MUTED());
            });
            ui.label(caption("This is the text that will be sent. Personal details were replaced (for example your Windows user name shows as <user>). You can still change anything on GitHub before you submit."));
            ui.add(
                egui::TextEdit::multiline(&mut format!("{title}\n\n{body}").as_str())
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(12)
                    .desired_width(f32::INFINITY),
            );
            if link.truncated {
                ui.label(caption(format!("This report is too long for a link ({} characters, the limit is {}). Send will copy the full text to your clipboard and open GitHub with the start of it. Paste to replace the text there.", feedback::pct(&body).len(), feedback::URL_BUDGET)).color(AMBER()));
            } else {
                ui.label(caption(format!(
                    "The whole report fits in the link ({} of {} characters).",
                    link.url.len(),
                    feedback::URL_BUDGET
                )));
            }
        });

        let mut send = false;
        let mut copy = false;
        let mut save = false;
        let mut open_folder = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if primary_button(ui, missing.is_none(), format!("{}  Send (opens GitHub)", icon::PAPER_PLANE_RIGHT))
                .on_hover_text("Opens your browser at the new-issue page with this text filled in. You press Submit there.")
                .clicked()
            {
                send = true;
            }
            if ui.add_enabled(missing.is_none(), egui::Button::new(format!("{}  Copy to clipboard", icon::COPY))).clicked() {
                copy = true;
            }
            if ui.add_enabled(missing.is_none(), egui::Button::new(format!("{}  Save to file", icon::DOWNLOAD_SIMPLE))).clicked() {
                save = true;
            }
            if ui.button(format!("{}  Open feedback folder", icon::FOLDER_OPEN)).clicked() {
                open_folder = true;
            }
            if ui
                .add_enabled(!d.is_blank() || !d.context.is_empty(), egui::Button::new(format!("{}  Clear the form", icon::TRASH)))
                .clicked()
            {
                clear = true;
            }
        });
        if let Some(m) = missing {
            ui.label(caption(m));
        }

        if send {
            let note = if link.truncated {
                ctx.copy_text(format!("{title}\n\n{body}"));
                " The report was too long for a link, so the full text is on your clipboard: paste it into the description box, replacing what is there."
            } else {
                ""
            };
            match crate::cmd::open_uri(&link.url) {
                Ok(()) => {
                    self.feedback.msg = Some((
                        true,
                        format!("GitHub is opening in your browser. Check the text, then press “Submit new issue”. Nothing has been sent yet.{note}"),
                    ));
                }
                Err(e) => {
                    ctx.copy_text(format!("{title}\n\n{body}"));
                    self.feedback.msg = Some((
                        false,
                        format!(
                            "Could not open the browser ({e}). The report was copied to your clipboard instead. Open {} and paste it.",
                            feedback::ISSUES_URL
                        ),
                    ));
                }
            }
        }
        if copy {
            ctx.copy_text(format!("{title}\n\n{body}"));
            self.feedback.msg = Some((true, "Copied. Paste it into a GitHub issue, an e-mail or a chat.".to_owned()));
        }
        if save {
            let stamp = crate::cmd::local_stamp(crate::cmd::now_unix());
            match feedback::save_report_in(&feedback::feedback_dir(), d.kind, &stamp, &title, &body) {
                Ok(p) => {
                    self.feedback.msg = Some((true, format!("Saved to {}", p.display())));
                    self.feedback.saved_path = Some(p);
                }
                Err(e) => self.feedback.msg = Some((false, format!("Could not save the report: {e}"))),
            }
        }
        if open_folder {
            let dir = feedback::feedback_dir();
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = crate::cmd::open_report_path(&dir) {
                self.feedback.msg = Some((false, format!("Could not open the folder: {e}")));
            }
        }
        if clear {
            let fb = &mut self.feedback;
            fb.draft = Draft::default();
            fb.saved = Draft::default();
            fb.dirty_at = None;
            fb.msg = Some((true, "Cleared. The saved draft was removed.".to_owned()));
            fb.saved_path = None;
            feedback::clear_draft();
        }
        if let Some((ok, m)) = self.feedback.msg.clone() {
            notice(ui, if ok { GREEN() } else { RED() }, |ui| {
                ui.add(egui::Label::new(ink(m)).wrap());
            });
        }

        let dirty = self.feedback.draft != self.feedback.saved;
        ui.label(caption(format!(
            "{} Your draft is kept on this PC only ({}) so it survives closing the app. Saved reports go to {}. No tokens, no telemetry, no network calls from this app.",
            if dirty { "Saving the draft…" } else { "Draft saved." },
            feedback::draft_path().display(),
            feedback::feedback_dir().display()
        )));
        ui.label(muted("Reports are public on GitHub once you submit them. Do not paste passwords or private files."));
    }
}

// ---------------------------------------------------------------------------------------------
// Linux preview: sample forms for the screenshots
// ---------------------------------------------------------------------------------------------

#[cfg(not(windows))]
impl App {
    pub(crate) fn feedback_shot_setup(&mut self, name: &str, ctx: &egui::Context) {
        self.feedback.from_page = "Software".to_owned();
        // The page the form was "opened from" (the sidebar entry reads this when the tab changes).
        self.prev_tab = Tab::Software;
        let d = &mut self.feedback.draft;
        *d = Draft::default();
        match name {
            "feedback-rating" => {
                d.kind = Kind::Feedback;
                d.title = "The self-healing timeline is easy to follow".to_owned();
                d.description =
                    "I could see what was fixed and when. It would help to have a button that jumps to the log file.".to_owned();
                d.rating = 4;
            }
            _ => {
                d.kind = Kind::Bug;
                d.title = "Software list is empty after pressing Refresh".to_owned();
                d.description = "I opened Software and pressed Refresh. The list said \"No programs found\" although many are installed. My profile folder is C:\\Users\\dana\\AppData\\Local\\Temp and this PC is called DANA-PC.".to_owned();
                d.steps = "1. Open Software\n2. Press Refresh\n3. The table stays empty".to_owned();
                d.include_details = true;
                self.feedback_details_wanted(ctx);
            }
        }
    }

    pub(crate) fn feedback_shot_ready(&self, name: &str) -> bool {
        !(name.starts_with("feedback") && self.feedback.inv_wait)
    }
}
