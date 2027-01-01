//! The Microsoft Office card on the Launch page (v0.9.2): one tile per installed Office program,
//! a safe-mode row and recent files. What may be started is decided in `office.rs`.

#![forbid(unsafe_code)]
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Sense, Stroke, Ui, Vec2};

use crate::icons as icon;
use crate::office::{self, App as OApp, Mode};
use crate::theme::{self, caption, card, h2, muted, notice, semi, BORDER, CARD, CARD_HOVER, MUTED, TEXT};
use crate::App;

fn color(app: OApp) -> Color32 {
    let [r, g, b] = app.rgb();
    Color32::from_rgb(r, g, b)
}

impl App {
    pub(crate) fn office_ui(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let mut action: Option<(OApp, Mode)> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::PACKAGE, theme::ACCENT(), 34.0);
                ui.vertical(|ui| {
                    ui.label(h2("Microsoft Office"));
                    ui.label(caption(match &self.office.c2r {
                        Some(c) => {
                            let mut parts = vec![format!("Version {}", c.version)];
                            if !c.channel.is_empty() {
                                parts.push(c.channel.clone());
                            }
                            if !c.products.is_empty() {
                                parts.push(c.products.clone());
                            }
                            if !c.install_path.is_empty() {
                                parts.push(c.install_path.clone());
                            }
                            parts.join("  ·  ")
                        }
                        None if self.office.apps.is_empty() => "No Office programs found".to_owned(),
                        None => "Installed programs only (no Click-to-Run details on this PC)".to_owned(),
                    }));
                });
            });
            if self.office.apps.is_empty() {
                ui.label(muted(if self.icon_rx.is_some() { "Looking for Office…" } else { "Word, Excel, PowerPoint, Outlook, OneNote, Access, Publisher, Visio, Project and Teams show up here when they are installed." }));
                return;
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(12.0);
                for f in &self.office.apps {
                    let tex = self.browser_icons.get(f.app.name()).and_then(Option::as_ref);
                    let hint = if f.store { "Microsoft Store app".to_owned() } else { f.path.display().to_string() };
                    if office_tile(ui, f.app, tex, f.store, &hint) {
                        action = Some((f.app, Mode::Normal));
                    }
                }
            });
            if self.office.apps.iter().any(|f| f.app.safe_switch().is_some() && !f.store) {
                egui::CollapsingHeader::new(semi("Safe mode (when an app crashes or hangs at start)")).id_salt("office-safe").show(ui, |ui| {
                    ui.label(caption("Starts the app with Microsoft's documented /safe switch: add-ins and customisations are skipped. Nothing is changed."));
                    ui.horizontal_wrapped(|ui| {
                        for f in self.office.apps.iter().filter(|f| f.app.safe_switch().is_some() && !f.store) {
                            if ui.button(format!("{}  {} (safe mode)", icon::SHIELD_CHECK, f.app.name())).clicked() {
                                action = Some((f.app, Mode::Safe));
                            }
                        }
                    });
                });
            }
            if self.office.recent.iter().any(|(_, v)| !v.is_empty()) {
                egui::CollapsingHeader::new(semi("Recent files")).id_salt("office-recent").default_open(true).show(ui, |ui| {
                    ui.label(caption("From Office's own recent lists. Only existing local documents are shown; macro-enabled files, network locations and web addresses are left out."));
                    let now = crate::cmd::now_unix();
                    for (app, list) in &self.office.recent {
                        for r in list {
                            ui.horizontal(|ui| {
                                ui.label(RichTextDot::dot(*app));
                                let name = crate::safety::file_name(&r.path).to_owned();
                                if ui.link(name).on_hover_text(format!("Open in {}\n{}", app.name(), r.path)).clicked() {
                                    action = Some((*app, Mode::Open(r.path.clone())));
                                }
                                if let Some(t) = r.opened {
                                    ui.label(caption(ago(now - t)));
                                }
                            });
                        }
                    }
                });
            }
        });
        if !self.office_status.is_empty() {
            notice(ui, theme::ACCENT(), |ui| {
                ui.label(egui::RichText::new(&self.office_status).color(TEXT()));
            });
        }
        if let Some((app, mode)) = action {
            if let Some(found) = self.office.find(app).cloned() {
                self.office_status = match office::launch(&found, &mode) {
                    Ok(()) => match &mode {
                        Mode::Normal => format!("Launched {}", app.name()),
                        Mode::Safe => format!("Launched {} in safe mode", app.name()),
                        Mode::Open(p) => format!("Opening {} in {}", crate::safety::file_name(p), app.name()),
                    },
                    Err(e) => format!("Could not start {}: {e}", app.name()),
                };
            }
        }
    }
}

/// A small coloured square for a list row.
struct RichTextDot;

impl RichTextDot {
    fn dot(app: OApp) -> egui::RichText {
        egui::RichText::new(icon::FILE_TEXT).color(color(app))
    }
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 90 => "just now".to_owned(),
        s if s < 3_600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3_600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// One Office tile: the program's own icon (or a coloured letter badge), its name, and a hint.
fn office_tile(ui: &mut Ui, app: OApp, tex: Option<&egui::TextureHandle>, store: bool, hint: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(150.0, 128.0), Sense::click());
    let hovered = resp.hovered();
    let c = color(app);
    let p = ui.painter();
    if hovered {
        p.add(
            egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: c.gamma_multiply(0.30) }
                .as_shape(rect, CornerRadius::same(14)),
        );
    }
    p.rect_filled(rect, CornerRadius::same(14), if hovered { CARD_HOVER() } else { CARD() });
    p.rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0_f32, if hovered { c.gamma_multiply(0.8) } else { BORDER() }),
        egui::StrokeKind::Inside,
    );
    let centre = rect.center_top() + Vec2::new(0.0, 46.0);
    match tex {
        Some(t) => {
            egui::Image::new(t).paint_at(ui, egui::Rect::from_center_size(centre, Vec2::splat(50.0)));
        }
        None => {
            let badge = egui::Rect::from_center_size(centre, Vec2::splat(50.0));
            p.rect_filled(badge, CornerRadius::same(12), c);
            p.text(
                centre + Vec2::new(0.0, 1.0),
                Align2::CENTER_CENTER,
                app.letter(),
                FontId::new(theme::PAGE_TITLE, theme::semibold_family()),
                theme::CARD(), // lint-colors: allow glyph on brand tile
            );
        }
    }
    p.text(
        rect.center_top() + Vec2::new(0.0, 90.0),
        Align2::CENTER_CENTER,
        app.name(),
        FontId::new(15.0, theme::semibold_family()),
        TEXT(),
    );
    p.text(
        rect.center_top() + Vec2::new(0.0, 110.0),
        Align2::CENTER_CENTER,
        if store { "Store app" } else { "Click to launch" },
        FontId::proportional(11.5),
        if hovered { c } else { MUTED() },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(hint).clicked()
}
