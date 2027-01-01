//! The Security page: score, per-check cards, and read-only details.

#![forbid(unsafe_code)]
use crate::icons as icon;
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};

use crate::pages::score_color;
use crate::security::{grade, open_action, Check, Scan, Sev, Status};
use crate::theme::{self, caption, card, gauge, h2, icon_badge, muted, notice, page_title, pill, semi, AMBER, GREEN, RED, TEXT};
use crate::App;

fn status_color(s: Status) -> Color32 {
    match s {
        Status::Pass => GREEN(),
        Status::Warn => AMBER(),
        Status::Fail => RED(),
    }
}

fn status_icon(s: Status) -> &'static str {
    match s {
        Status::Pass => icon::CHECK_CIRCLE,
        Status::Warn => icon::WARNING,
        Status::Fail => icon::X_CIRCLE,
    }
}

impl App {
    pub(crate) fn security_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_title(
            ui,
            icon::SHIELD_CHECK,
            "Security",
            "Read-only checks. Nothing is changed automatically; buttons only open the relevant Windows page.",
        );

        let mut rescan = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                match self.scan.score() {
                    Some(score) => {
                        let col = score_color(score);
                        gauge(ui, "sec_score", score as f32 / 100.0, col, &score.to_string(), "of 100", 108.0);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.add_space(20.0);
                            ui.horizontal(|ui| {
                                ui.label(h2("Security score"));
                                pill(ui, None, grade(score), col);
                            });
                            ui.horizontal(|ui| {
                                let (p, w, f) = self.scan.counts();
                                pill(ui, Some(icon::CHECK_CIRCLE), &format!("{p} pass"), GREEN());
                                pill(ui, Some(icon::WARNING), &format!("{w} warn"), AMBER());
                                pill(ui, Some(icon::X_CIRCLE), &format!("{f} fail"), RED());
                            });
                            if self.scan.running() {
                                ui.label(caption(format!("Scanning… {}/{} checks done", self.scan.done(), Scan::titles().count())));
                            } else if let Some(t) = &self.scan.finished_at {
                                ui.label(caption(format!("Last scan finished at {t}")));
                            }
                        });
                    }
                    None => {
                        crate::theme::spinner(ui);
                        ui.label(muted("Running checks…"));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!self.scan.running(), egui::Button::new(format!("{}  Rescan", icon::ARROWS_CLOCKWISE))).clicked() {
                        rescan = true;
                    }
                });
            });
        });

        if !self.scan.admin {
            notice(ui, AMBER(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::graphics::spot_inline(ui, "permission", 40.0);
                    ui.label(RichText::new(icon::WARNING).size(theme::SECTION).color(AMBER()));
                    ui.label(
                        RichText::new(
                            "Not running as administrator. BitLocker, process paths and port owners may be incomplete. \
                             Right-click the app and choose \"Run as administrator\" for full coverage.",
                        )
                        .color(AMBER()),
                    );
                });
            });
        }

        if !self.scan.running() && self.scan.score().is_some() {
            let (_, w, f) = self.scan.counts();
            if w == 0 && f == 0 {
                card(ui, |ui| {
                    crate::graphics::state_block(ui, "all-clear", "All clear", "Every security check passed.");
                });
            }
        }

        let mut open: Option<&'static str> = None;
        let mut jump: Option<u32> = None;
        let mut explain: Option<crate::explain::Facts> = None;
        for (i, title) in Scan::titles().enumerate() {
            let check: Option<&Check> = self.scan.results[i].as_ref();
            card(ui, |ui| match check {
                None => {
                    ui.horizontal(|ui| {
                        crate::theme::spinner(ui);
                        ui.label(semi(title));
                        ui.label(caption("checking…"));
                    });
                }
                Some(c) => {
                    let col = status_color(c.status);
                    ui.horizontal(|ui| {
                        icon_badge(ui, status_icon(c.status), col, 40.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                ui.label(h2(c.title));
                                pill(ui, Some(status_icon(c.status)), c.status.label(), col);
                            });
                            ui.label(muted(&c.summary));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            if let Some(a) = &c.action {
                                if ui.button(format!("{}  {}", a.label, icon::ARROW_SQUARE_OUT)).clicked() {
                                    open = Some(a.uri);
                                }
                            }
                            if ui
                                .button(format!("{}  Explain this", icon::SPARKLE))
                                .on_hover_text("Ask the AI chat what this result means, whether it is safe and whether to worry")
                                .clicked()
                            {
                                explain = Some(crate::explain::finding(c));
                            }
                        });
                    });
                    if !c.details.is_empty() {
                        egui::CollapsingHeader::new(caption(format!("Details ({})", c.details.len())))
                            .id_salt(("sec_details", i))
                            .default_open(c.details.iter().any(|d| d.sev != Sev::Info) && c.details.len() <= 12)
                            .show(ui, |ui| {
                                for d in &c.details {
                                    ui.horizontal_wrapped(|ui| {
                                        let (dot, color) = match d.sev {
                                            Sev::Info => (icon::DOT_OUTLINE, theme::FAINT()),
                                            Sev::Warn => (icon::WARNING, AMBER()),
                                            Sev::Bad => (icon::X_CIRCLE, RED()),
                                        };
                                        ui.label(RichText::new(dot).color(color));
                                        ui.label(RichText::new(&d.text).color(if d.sev == Sev::Info { TEXT() } else { color }));
                                        let startup = c.title.to_ascii_lowercase().contains("startup");
                                        if (startup || d.sev != Sev::Info)
                                            && ui
                                                .small_button(format!("{} Explain", icon::SPARKLE))
                                                .on_hover_text("Ask the AI chat about this line")
                                                .clicked()
                                        {
                                            explain = Some(crate::explain::finding_detail(c, d));
                                        }
                                        if let Some(pid) = d.pid {
                                            if d.sev != Sev::Info && ui.small_button("Show").clicked() {
                                                jump = Some(pid);
                                            }
                                        }
                                    });
                                }
                            });
                    }
                }
            });
        }

        if let Some(uri) = open {
            open_action(uri);
            self.status = "Opened the Windows page for this setting".to_owned();
        }
        if let Some(pid) = jump {
            self.jump_to_process(pid);
        }
        if let Some(f) = explain {
            self.explain(f);
        }
        if rescan {
            self.rescan(ctx);
        }
    }
}
