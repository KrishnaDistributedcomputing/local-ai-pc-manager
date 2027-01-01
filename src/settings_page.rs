//! Settings page (v0.15.0): Appearance and Text size, moved here from the sidebar footer.
//!
//! The choices use the same saved files as before (appearance.txt and text-size.txt), so a choice
//! made in an earlier version is kept. The layout is a labelled grid: a label column on the left and
//! the control column beside it, both left-aligned (docs/TEXT_STYLE.md, admin panel layout).

#![forbid(unsafe_code)]

use eframe::egui::{self, RichText, Ui};

use crate::icons as icon;
use crate::theme::{self, caption, card, muted, page_header};
use crate::App;

impl App {
    pub(crate) fn settings_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        page_header(ui, icon::GEAR_SIX, "Settings", "Appearance and text size for Procwell", |_| {});

        card(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("settings_grid").num_columns(2).spacing([28.0, 16.0]).min_col_width(190.0).show(ui, |ui| {
                // Appearance: Light (default), Dark, or follow Windows.
                ui.vertical(|ui| {
                    ui.label(theme::semi("Appearance"));
                    ui.label(caption("Light, Dark, or Same as Windows."));
                });
                let mut pick = None;
                ui.vertical(|ui| {
                    let cur = theme::preference();
                    egui::ComboBox::from_id_salt("settings_appearance")
                        .selected_text(RichText::new(cur.label()).size(theme::BODY))
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for p in theme::ThemePref::ALL {
                                if ui.selectable_label(cur == p, p.label()).clicked() && cur != p {
                                    pick = Some(p);
                                }
                            }
                        })
                        .response
                        .on_hover_text("Light is the default. Same as Windows follows the Windows app colour mode.");
                });
                ui.end_row();
                if let Some(p) = pick {
                    theme::set_preference(ui.ctx(), p);
                    if let Err(e) = theme::save_preference(p) {
                        self.status = format!("Appearance changed for now, but could not be saved: {e}");
                    }
                }

                // Text size: Small, Default or Large (egui zoom), saved between runs.
                ui.vertical(|ui| {
                    ui.label(theme::semi("Text size"));
                    ui.label(caption("Small (90%), Default (100%) or Large (125%)."));
                });
                let mut size_pick = None;
                ui.vertical(|ui| {
                    let cur = theme::text_size();
                    egui::ComboBox::from_id_salt("settings_text_size")
                        .selected_text(RichText::new(cur.label()).size(theme::BODY))
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for t in theme::TextSize::ALL {
                                if ui.selectable_label(cur == t, t.label()).clicked() && cur != t {
                                    size_pick = Some(t);
                                }
                            }
                        })
                        .response
                        .on_hover_text("Makes all text and controls smaller or larger. Ctrl+plus, Ctrl+minus and Ctrl+0 also zoom.");
                    ui.add_space(4.0);
                    ui.label(muted("You can also press Ctrl+plus or Ctrl+minus to zoom, and Ctrl+0 to go back to 100%."));
                });
                ui.end_row();
                if let Some(t) = size_pick {
                    theme::set_text_size(ui.ctx(), t);
                    if let Err(e) = theme::save_text_size(t) {
                        self.status = format!("Text size changed for now, but could not be saved: {e}");
                    }
                }

                // Disk actions: Recycle Bin preview is off by default.
                ui.vertical(|ui| {
                    ui.label(theme::semi("Disk actions"));
                    ui.label(caption("Open in Explorer is always on. Recycle Bin is a Preview."));
                });
                ui.vertical(|ui| {
                    let mut on = crate::disk_actions::recycle_preview_enabled();
                    if ui
                        .checkbox(&mut on, crate::disk_actions::RECYCLE_PREVIEW_LABEL)
                        .on_hover_text(
                            "Off by default. When on, a modal asks before each move and Windows must confirm Recycle Bin placement.",
                        )
                        .changed()
                    {
                        if let Err(e) = crate::disk_actions::save_recycle_preview_enabled(on) {
                            self.status = format!("Could not save the Recycle Bin preview choice: {e}");
                        }
                    }
                    ui.label(muted("Leave this off unless you want to try moving a folder to the Recycle Bin from Disk usage."));
                });
                ui.end_row();
            });
        });
        ui.label(caption("Your choices are saved on this PC and used again the next time Procwell starts."));
    }
}
