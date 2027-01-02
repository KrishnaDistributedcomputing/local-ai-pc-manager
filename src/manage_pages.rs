//! UI for the IT-management pages: Inventory, Software, Patches, Services, Event Logs,
//! Scheduled Tasks and Reports. Data comes from `manage::Job`s; actions go through `manage::Ops`
//! after a confirmation dialog.

#![forbid(unsafe_code)]

/// How long a loaded Inventory or Software list is reused before it is read again in the background.
pub(crate) const CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);
use crate::icons as icon;
use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, Sense, Ui, Vec2};
use egui_extras::{Column, TableBuilder};

use crate::manage::{
    imp, service_protected, Event, Inventory, Job, Level, LogName, Ops, Patches, Program, Range, Reload, Service, StartType, SvcOp, Task,
};
use crate::procs::{fmt_bytes, fmt_uptime};
use crate::report::{self, ReportData, Written};
use crate::theme::{
    self, caption, card, card_eq, kv_grid, loading, muted, notice, num, page_header, pill, primary_button, semi, stat_tile, table_head,
    ACCENT, AMBER, FAINT, GREEN, MUTED, RED, TEAL, TEXT, VIOLET,
};
use crate::App;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SwSort {
    Name,
    Installed,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SvcFilter {
    All,
    Running,
    Stopped,
}

pub enum Pending {
    Uninstall(String, crate::safety::UninstallPlan),
    Service(String, SvcOp),
    StartType(String, StartType),
    Task(String, bool),
}

pub struct Confirm {
    pub title: String,
    pub lines: Vec<(String, Color32)>,
    pub button: String,
    pub danger: bool,
    pub action: Pending,
}

pub struct Mgmt {
    pub inventory: Job<Inventory>,
    pub software: Job<Vec<Program>>,
    pub patches: Job<Patches>,
    pub services: Job<Vec<Service>>,
    pub events: Job<Vec<Event>>,
    events_for: Option<(LogName, Range)>,
    pub tasks: Job<Vec<Task>>,
    pub report: Job<Written>,
    report_wanted: bool,
    pub ops: Ops,
    pub confirm: Option<Confirm>,
    pub sw_search: String,
    pub sw_sort: SwSort,
    /// Filtered/sorted software rows, reused until search, sort or the job generation changes.
    sw_view: Option<(u64, String, SwSort, std::rc::Rc<Vec<Program>>)>,
    pub svc_search: String,
    pub svc_filter: SvcFilter,
    pub svc_selected: Option<String>,
    pub svc_start: StartType,
    pub ev_log: LogName,
    pub ev_range: Range,
    pub ev_levels: [bool; 4],
    pub ev_source: String,
    pub ev_selected: Option<usize>,
    pub task_search: String,
    pub task_flagged: bool,
    pub task_hide_ms: bool,
    pub task_selected: Option<String>,
}

impl Mgmt {
    pub fn new() -> Self {
        Self {
            inventory: Job::new(),
            software: Job::new(),
            patches: Job::new(),
            services: Job::new(),
            events: Job::new(),
            events_for: None,
            tasks: Job::new(),
            report: Job::new(),
            report_wanted: false,
            ops: Ops::new(),
            confirm: None,
            sw_search: String::new(),
            sw_sort: SwSort::Name,
            sw_view: None,
            svc_search: String::new(),
            svc_filter: SvcFilter::All,
            svc_selected: None,
            svc_start: StartType::Manual,
            ev_log: LogName::System,
            ev_range: Range::Day,
            ev_levels: [true; 4],
            ev_source: String::new(),
            ev_selected: None,
            task_search: String::new(),
            task_flagged: false,
            task_hide_ms: false,
            task_selected: None,
        }
    }
}

fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    needle_lower.is_empty() || hay.to_lowercase().contains(needle_lower)
}

fn refresh_button(ui: &mut Ui, busy: bool) -> bool {
    if busy {
        crate::theme::spinner(ui);
        false
    } else {
        ui.button(format!("{}  Refresh", icon::ARROWS_CLOCKWISE)).clicked()
    }
}

fn error_card(ui: &mut Ui, what: &str, e: &str) {
    notice(ui, AMBER(), |ui| {
        let text = format!("{what}: {e}");
        let lower = text.to_lowercase();
        let spot = if lower.contains("denied") || lower.contains("admin") || lower.contains("privilege") { "permission" } else { "error" };
        crate::graphics::spot(ui, spot, 104.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(icon::WARNING).size(theme::SECTION).color(AMBER()));
            ui.label(RichText::new(format!("{what}: {e}")).color(AMBER()));
        });
        crate::feedback::report_button(ui, what, &format!("{what}: {e}"));
    });
}

fn level_color(l: Level) -> Color32 {
    match l {
        Level::Critical => RED(),
        Level::Error => RED(),
        Level::Warning => AMBER(),
        Level::AuditFailure => VIOLET(),
    }
}

fn level_icon(l: Level) -> &'static str {
    match l {
        Level::Critical => icon::SIREN,
        Level::Error => icon::X_CIRCLE,
        Level::Warning => icon::WARNING,
        Level::AuditFailure => icon::LOCK_KEY,
    }
}

fn state_color(state: &str) -> Color32 {
    match state {
        "Running" | "Ready" => GREEN(),
        "Stopped" | "Disabled" => FAINT(),
        _ => AMBER(),
    }
}

/// Text cell that truncates with an ellipsis and shows the full text on hover.
fn cell_text(ui: &mut Ui, text: RichText, full: &str) {
    let r = ui.add(egui::Label::new(text).truncate());
    if !full.is_empty() {
        r.on_hover_text(full);
    }
}

fn row_icon(ui: &mut Ui, ic: &str, color: Color32) {
    ui.add_space(4.0);
    ui.label(RichText::new(ic).size(15.0).color(color));
}

fn days_since(date: &str) -> Option<i64> {
    let mut p = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    Some((crate::cmd::now_unix() - crate::cmd::days_from_civil(y, m, d) * 86_400).div_euclid(86_400))
}

impl App {
    /// Collect finished loads and actions. Called once per frame.
    pub(crate) fn poll_mgmt(&mut self, ctx: &egui::Context) {
        let m = &mut self.mgmt;
        m.inventory.poll();
        m.software.poll();
        m.patches.poll();
        m.services.poll();
        m.events.poll();
        m.tasks.poll();
        let report_was_loading = m.report.loading();
        m.report.poll();
        for done in m.ops.poll() {
            self.status = done.message;
            let _ = done.ok;
            match done.reload {
                Reload::Services => m.services.start(ctx, imp::load_services),
                Reload::Tasks => m.tasks.start(ctx, imp::load_tasks),
                Reload::Software => m.software.start(ctx, imp::load_software),
                Reload::Nothing | Reload::Processes | Reload::EndedProcess => {}
            }
        }
        if m.report_wanted && !m.inventory.loading() && !m.software.loading() && !m.patches.loading() && !self.scan.running() {
            m.report_wanted = false;
            let data = self.report_data();
            let dir = imp::documents_dir().join("Windows Toolbox Reports");
            self.mgmt.report.start(ctx, move || {
                let w = report::write(&data, dir)?;
                let _ = imp::open_path(&w.html);
                Ok(w)
            });
        }
        if report_was_loading && !self.mgmt.report.loading() {
            self.status = match &self.mgmt.report.data {
                Some(Ok(w)) => format!("Report saved to {}", w.html.display()),
                Some(Err(e)) => format!("Report failed: {e}"),
                None => String::new(),
            };
        }
    }

    // -----------------------------------------------------------------------------------------
    // Inventory
    // -----------------------------------------------------------------------------------------

    pub(crate) fn inventory_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.mgmt.inventory.ensure_ttl(ctx, CACHE_TTL, imp::load_inventory);
        let busy = self.mgmt.inventory.loading();
        let mut refresh = false;
        page_header(ui, icon::DESKTOP_TOWER, "Inventory", "Hardware, firmware and operating system of this PC", |ui| {
            refresh = refresh_button(ui, busy);
        });
        if refresh {
            self.mgmt.inventory.start(ctx, imp::load_inventory);
        }
        if let Some(e) = self.mgmt.inventory.err() {
            error_card(ui, "Could not read the inventory", e);
            return;
        }
        let Some(inv) = self.mgmt.inventory.ok_rc() else {
            loading(ui, "Reading hardware information…");
            return;
        };
        for n in &inv.notes {
            error_card(ui, "Partial data", n);
        }

        let g = |s: &[(String, String)], k: &str| Inventory::get(s, k).unwrap_or("—").to_owned();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                let slots = inv.mem_slots.map_or(String::new(), |s| format!("{} of {s} slots used", inv.memory.len()));
                if k == 0 {
                    stat_tile(ui, icon::LAPTOP, ACCENT(), "Device", &g(&inv.system, "Model"), &g(&inv.system, "Manufacturer"));
                } else if k == 1 {
                    stat_tile(
                        ui,
                        icon::WINDOWS_LOGO,
                        TEAL(),
                        "Operating system",
                        &g(&inv.os, "Edition").replace("Microsoft ", ""),
                        &format!("{} · build {}", g(&inv.os, "Version"), g(&inv.os, "Build")),
                    );
                } else if k == 2 {
                    stat_tile(
                        ui,
                        icon::CPU,
                        RED(),
                        "Processor",
                        &short_cpu(&g(&inv.cpu, "Model")),
                        &(g(&inv.cpu, "Cores / threads").replace(" / ", " cores · ") + " threads"),
                    );
                } else if k == 3 {
                    stat_tile(ui, icon::MEMORY, VIOLET(), "Memory", &fmt_bytes(inv.mem_total), &slots);
                }
            });
        });

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "inv1", 0, |ui| {
                        section_title(ui, icon::IDENTIFICATION_CARD, ACCENT(), "System");
                        kv_grid(ui, "inv_sys", &inv.system);
                    });
                } else if k == 1 {
                    card_eq(ui, "inv1", 1, |ui| {
                        section_title(ui, icon::WINDOWS_LOGO, TEAL(), "Operating system");
                        kv_grid(ui, "inv_os", &inv.os);
                    });
                }
            });
        });
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "inv2", 0, |ui| {
                        section_title(ui, icon::CPU, RED(), "Processor");
                        kv_grid(ui, "inv_cpu", &inv.cpu);
                    });
                } else if k == 1 {
                    card_eq(ui, "inv2", 1, |ui| {
                        section_title(ui, icon::CIRCUITRY, AMBER(), "BIOS and motherboard");
                        kv_grid(ui, "inv_fw", &inv.firmware);
                    });
                }
            });
        });

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "inv3", 0, |ui| {
                        section_title(ui, icon::MEMORY, VIOLET(), "Memory modules");
                        if inv.memory.is_empty() {
                            ui.label(muted("Module details are not available."));
                        }
                        egui::Grid::new("inv_mem").num_columns(4).spacing([18.0, 10.0]).striped(false).show(ui, |ui| {
                            for h in ["Slot", "Size", "Speed", "Part"] {
                                table_head(ui, h, false);
                            }
                            ui.end_row();
                            for m in &inv.memory {
                                ui.label(semi(&m.slot));
                                theme::num_cell(ui, fmt_bytes(m.capacity), theme::TEXT());
                                theme::num_cell(ui, m.speed_mhz.map_or("—".to_owned(), |s| format!("{s} MT/s")), theme::TEXT());
                                ui.label(muted(format!("{} {}", m.manufacturer, m.part).trim()));
                                ui.end_row();
                            }
                        });
                    });
                } else if k == 1 {
                    card_eq(ui, "inv3", 1, |ui| {
                        section_title(ui, icon::HARD_DRIVES, AMBER(), "Storage");
                        if inv.disks.is_empty() {
                            ui.label(muted("No physical disks reported."));
                        }
                        for (i, d) in inv.disks.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(if d.media == "HDD" { icon::HARD_DRIVE } else { icon::LIGHTNING })
                                        .size(18.0)
                                        .color(MUTED()),
                                );
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(semi(&d.model));
                                    ui.label(caption(format!("{:.0} GB · {} · {}", d.size as f64 / 1e9, d.media, d.bus)));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (c, ic) = match d.health.as_str() {
                                        "Healthy" => (GREEN(), icon::CHECK_CIRCLE),
                                        "Unknown" => (MUTED(), icon::QUESTION),
                                        "Warning" => (AMBER(), icon::WARNING),
                                        _ => (RED(), icon::X_CIRCLE),
                                    };
                                    pill(ui, Some(ic), &d.health, c);
                                });
                            });
                        }
                    });
                }
            });
        });

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "inv4", 0, |ui| {
                        section_title(ui, icon::MONITOR, GREEN(), "Graphics");
                        for (i, gpu) in inv.gpus.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            ui.label(semi(&gpu.name));
                            let mut bits = vec![format!("Driver {}", gpu.driver)];
                            if let Some(v) = gpu.vram {
                                bits.push(format!("{} VRAM", fmt_bytes(v)));
                            }
                            if !gpu.resolution.is_empty() {
                                bits.push(gpu.resolution.clone());
                            }
                            ui.label(caption(bits.join(" · ")));
                        }
                    });
                } else if k == 1 {
                    card_eq(ui, "inv4", 1, |ui| {
                        section_title(ui, icon::NETWORK, ACCENT(), "Network adapters");
                        for (i, n) in inv.nics.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.label(semi(&n.name));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    pill(ui, None, if n.dhcp { "DHCP" } else { "Static" }, if n.dhcp { ACCENT() } else { MUTED() });
                                });
                            });
                            let rows = vec![
                                ("MAC".to_owned(), n.mac.clone()),
                                ("IP".to_owned(), n.ips.join(", ")),
                                ("Gateway".to_owned(), n.gateway.join(", ")),
                                ("DNS".to_owned(), n.dns.join(", ")),
                            ];
                            let rows: Vec<_> = rows.into_iter().filter(|(_, v)| !v.is_empty()).collect();
                            kv_grid(ui, &format!("nic{i}"), &rows);
                        }
                    });
                }
            });
        });
        if let Some(t) = &self.mgmt.inventory.loaded_at {
            ui.label(caption(format!("Read at {t}")));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Software
    // -----------------------------------------------------------------------------------------

    pub(crate) fn software_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.mgmt.software.ensure_ttl(ctx, CACHE_TTL, imp::load_software);
        let busy = self.mgmt.software.loading();
        let mut refresh = false;
        let mut appwiz = false;
        page_header(ui, icon::PACKAGE, "Software", "Installed programs from the Windows uninstall registry", |ui| {
            refresh = refresh_button(ui, busy);
            if ui.button(format!("{}  Programs and Features", icon::ARROW_SQUARE_OUT)).clicked() {
                appwiz = true;
            }
        });
        if refresh {
            self.mgmt.software.start(ctx, imp::load_software);
        }
        if appwiz {
            self.mgmt.ops.run(ctx, Reload::Nothing, imp::open_programs_and_features);
        }
        if let Some(e) = self.mgmt.software.err() {
            error_card(ui, "Could not list programs", e);
            return;
        }
        let q = self.mgmt.sw_search.trim().to_lowercase();
        let sort = self.mgmt.sw_sort;
        let gen = self.mgmt.software.generation();
        let (total, total_kb, rebuilt) = {
            let Some(all) = self.mgmt.software.ok() else {
                loading(ui, "Reading installed programs…");
                return;
            };
            let total_kb: u64 = all.iter().filter_map(|p| p.size_kb).sum();
            let total = all.len();
            let stale = match &self.mgmt.sw_view {
                Some((g, cq, cs, _)) => *g != gen || *cq != q || *cs != sort,
                None => true,
            };
            let rebuilt = if stale {
                let mut list: Vec<Program> =
                    all.iter().filter(|p| contains_ci(&p.name, &q) || contains_ci(&p.publisher, &q)).cloned().collect();
                match sort {
                    SwSort::Name => {}
                    SwSort::Installed => list.sort_by(|a, b| b.installed.cmp(&a.installed)),
                    SwSort::Size => list.sort_by_key(|p| std::cmp::Reverse(p.size_kb.unwrap_or(0))),
                }
                Some(list)
            } else {
                None
            };
            (total, total_kb, rebuilt)
        };
        if let Some(list) = rebuilt {
            self.mgmt.sw_view = Some((gen, q, sort, std::rc::Rc::new(list)));
        }
        let list = std::rc::Rc::clone(&self.mgmt.sw_view.as_ref().expect("sw_view filled above").3);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon::MAGNIFYING_GLASS).color(MUTED()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.mgmt.sw_search)
                        .hint_text("Search name or publisher")
                        .desired_width(280.0)
                        .margin(egui::Margin::symmetric(4, 2)),
                );
                ui.add_space(12.0);
                ui.label(muted("Sort by"));
                ui.selectable_value(&mut self.mgmt.sw_sort, SwSort::Name, "Name");
                ui.selectable_value(&mut self.mgmt.sw_sort, SwSort::Installed, "Newest");
                ui.selectable_value(&mut self.mgmt.sw_sort, SwSort::Size, "Size");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(caption(format!("{} of {total} programs · {} on disk", list.len(), fmt_bytes(total_kb * 1024))))
                            .wrap(),
                    );
                });
            });
        });

        let mut uninstall: Option<Program> = None;
        let h = (ui.available_height() - 8.0).max(240.0);
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(h)
            // Minimum widths fit a 1024 pt wide window (about 730 pt of content); wider windows grow the name column.
            .column(Column::remainder().at_least(170.0).clip(true))
            .column(Column::exact(110.0).clip(true))
            .column(Column::exact(150.0).clip(true))
            .column(Column::exact(90.0))
            .column(Column::exact(76.0))
            .column(Column::exact(100.0))
            .header(34.0, |mut hd| {
                hd.col(|ui| table_head(ui, "Name", false));
                hd.col(|ui| table_head(ui, "Version", false));
                hd.col(|ui| table_head(ui, "Publisher", false));
                hd.col(|ui| table_head(ui, "Installed", false));
                hd.col(|ui| table_head(ui, "Size", true));
                hd.col(|_| {});
            })
            .body(|body| {
                body.rows(34.0, list.len(), |mut row| {
                    let p = &list[row.index()];
                    row.col(|ui| {
                        row_icon(ui, icon::PACKAGE, if p.scope == "Current user" { TEAL() } else { MUTED() });
                        cell_text(ui, RichText::new(&p.name).color(TEXT()), &format!("{}\n{}", p.name, p.scope));
                    });
                    row.col(|ui| cell_text(ui, num(&p.version).color(MUTED()), &p.version));
                    row.col(|ui| cell_text(ui, muted(&p.publisher), &p.publisher));
                    row.col(|ui| {
                        ui.label(num(if p.installed.is_empty() { "—" } else { &p.installed }).color(MUTED()));
                    });
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            theme::num_cell(ui, p.size_kb.map_or("—".to_owned(), |k| fmt_bytes(k * 1024)), MUTED());
                        });
                    });
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(6.0);
                            if ui
                                .add_enabled(p.uninstall.is_some(), egui::Button::new(RichText::new("Uninstall…").size(13.0)).small())
                                .clicked()
                            {
                                uninstall = Some(p.clone());
                            }
                        });
                    });
                });
            });
        if let Some(p) = uninstall {
            // The registry string is parsed and judged here; the dialog shows exactly what will run.
            match imp::plan_uninstall(&p) {
                Ok(plan) => {
                    let mut lines = vec![
                        (format!("Start the uninstaller for {} {}?", p.name, p.version), TEXT()),
                        ("The program's own uninstaller opens; nothing is removed until you confirm there.".to_owned(), MUTED()),
                        ("This exact command will run:".to_owned(), MUTED()),
                        (plan.command_line(), FAINT()),
                    ];
                    if plan.signature != crate::safety::FileSig::NotChecked {
                        lines.push((format!("Signature: {}", plan.signature.label()), MUTED()));
                    }
                    for w in &plan.warnings {
                        lines.push((format!("{} {w}", icon::WARNING), AMBER()));
                    }
                    self.mgmt.confirm = Some(Confirm {
                        title: "Uninstall program?".to_owned(),
                        lines,
                        button: "Start uninstaller".to_owned(),
                        danger: true,
                        action: Pending::Uninstall(p.name.clone(), plan),
                    });
                }
                Err(e) => {
                    self.status = format!("Not started: {e}. Use Programs and Features for this one.");
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Patches
    // -----------------------------------------------------------------------------------------

    pub(crate) fn patches_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.mgmt.patches.ensure_ttl(ctx, CACHE_TTL, imp::load_patches);
        let busy = self.mgmt.patches.loading();
        let mut refresh = false;
        let mut open: Option<&'static str> = None;
        page_header(ui, icon::BANDAIDS, "Patches", "Installed Windows updates (hotfixes)", |ui| {
            refresh = refresh_button(ui, busy);
            if ui.button(format!("{}  Update history", icon::CLOCK_COUNTER_CLOCKWISE)).clicked() {
                open = Some("ms-settings:windowsupdate-history");
            }
            if primary_button(ui, true, format!("{}  Open Windows Update", icon::ARROW_SQUARE_OUT)).clicked() {
                open = Some("ms-settings:windowsupdate");
            }
        });
        if refresh {
            self.mgmt.patches.start(ctx, imp::load_patches);
        }
        if let Some(uri) = open {
            crate::security::open_action(uri);
            self.status = "Opened Windows Update settings".to_owned();
        }
        if let Some(e) = self.mgmt.patches.err() {
            error_card(ui, "Could not list updates", e);
            return;
        }
        let Some(p) = self.mgmt.patches.ok_rc() else {
            loading(ui, "Reading installed updates…");
            return;
        };
        let age = p.last_install.as_deref().and_then(days_since);
        let (state, state_col, state_ic) = match age {
            Some(d) if d <= 35 => ("Up to date", GREEN(), icon::CHECK_CIRCLE),
            Some(d) if d <= 90 => ("Check for updates", AMBER(), icon::WARNING),
            Some(_) => ("Out of date", RED(), icon::X_CIRCLE),
            None => ("Unknown", MUTED(), icon::QUESTION),
        };
        let security = p.list.iter().filter(|x| x.description.to_lowercase().contains("security")).count();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                if k == 0 {
                    stat_tile(ui, state_ic, state_col, "Patch status", state, "Never auto-installed");
                } else if k == 1 {
                    stat_tile(
                        ui,
                        icon::CALENDAR_CHECK,
                        ACCENT(),
                        "Last update installed",
                        p.last_install.as_deref().unwrap_or("Unknown"),
                        &age.map_or(String::new(), |d| if d == 0 { "today".to_owned() } else { format!("{d} day(s) ago") }),
                    );
                } else if k == 2 {
                    stat_tile(
                        ui,
                        icon::STACK,
                        VIOLET(),
                        "Installed updates",
                        &p.list.len().to_string(),
                        &format!("{security} security updates"),
                    );
                    if p.pending_reboot {
                    } else if k == 3 {
                        stat_tile(ui, icon::ARROW_CLOCKWISE, AMBER(), "Restart", "Pending", "Restart to finish installing");
                    } else {
                        stat_tile(ui, icon::POWER, GREEN(), "Restart", "Not needed", "No updates waiting for a restart");
                    }
                }
            });
        });

        if state == "Up to date" && !p.pending_reboot {
            card(ui, |ui| {
                crate::graphics::state_block(ui, "all-clear", "All clear", "Windows is up to date and no restart is waiting.");
            });
        }

        let h = (ui.available_height() - 8.0).max(240.0);
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(h)
            .column(Column::exact(140.0))
            .column(Column::exact(170.0))
            .column(Column::exact(120.0))
            .column(Column::remainder().at_least(160.0).clip(true))
            .header(34.0, |mut hd| {
                hd.col(|ui| table_head(ui, "Update", false));
                hd.col(|ui| table_head(ui, "Type", false));
                hd.col(|ui| table_head(ui, "Installed", false));
                hd.col(|ui| table_head(ui, "Installed by", false));
            })
            .body(|body| {
                body.rows(34.0, p.list.len(), |mut row| {
                    let x = &p.list[row.index()];
                    row.col(|ui| {
                        row_icon(ui, icon::SEAL_CHECK, ACCENT());
                        theme::num_cell(ui, &x.kb, TEXT());
                    });
                    row.col(|ui| {
                        let sec = x.description.to_lowercase().contains("security");
                        pill(ui, sec.then_some(icon::SHIELD_CHECK), &x.description, if sec { TEAL() } else { MUTED() });
                    });
                    row.col(|ui| {
                        ui.label(num(if x.installed.is_empty() { "—" } else { &x.installed }).color(MUTED()));
                    });
                    row.col(|ui| cell_text(ui, muted(&x.installed_by), &x.installed_by));
                });
            });
    }

    // -----------------------------------------------------------------------------------------
    // Services
    // -----------------------------------------------------------------------------------------

    pub(crate) fn services_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.mgmt.services.ensure(ctx, imp::load_services);
        let busy = self.mgmt.services.loading() || self.mgmt.ops.running > 0;
        let mut refresh = false;
        page_header(ui, icon::GEAR_SIX, "Services", "Windows services: status, start type, start / stop / restart", |ui| {
            refresh = refresh_button(ui, busy);
        });
        if refresh {
            self.mgmt.services.start(ctx, imp::load_services);
        }
        if !self.scan.admin {
            notice(ui, AMBER(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::graphics::spot_inline(ui, "permission", 40.0);
                    ui.label(RichText::new(icon::SHIELD_WARNING).size(theme::SECTION).color(AMBER()));
                    ui.label(
                        RichText::new(
                            "Starting, stopping and reconfiguring services needs administrator rights. Viewing works without them.",
                        )
                        .color(AMBER()),
                    );
                });
            });
        }
        if let Some(e) = self.mgmt.services.err() {
            error_card(ui, "Could not list services", e);
            return;
        }
        let Some(all) = self.mgmt.services.ok() else {
            loading(ui, "Reading services…");
            return;
        };
        let running = all.iter().filter(|s| s.state == "Running").count();
        let q = self.mgmt.svc_search.trim().to_lowercase();
        let filter = self.mgmt.svc_filter;
        let list: Vec<Service> = all
            .iter()
            .filter(|s| match filter {
                SvcFilter::All => true,
                SvcFilter::Running => s.state == "Running",
                SvcFilter::Stopped => s.state != "Running",
            })
            .filter(|s| contains_ci(&s.display, &q) || contains_ci(&s.name, &q))
            .cloned()
            .collect();
        let selected = self.mgmt.svc_selected.as_ref().and_then(|n| all.iter().find(|s| &s.name == n)).cloned();
        let total = all.len();

        let mut pending: Option<Confirm> = None;
        let mut explain_svc: Option<crate::explain::Facts> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::MAGNIFYING_GLASS).color(MUTED()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.mgmt.svc_search)
                        .hint_text("Search services")
                        .desired_width(240.0)
                        .margin(egui::Margin::symmetric(4, 2)),
                );
                ui.add_space(12.0);
                ui.selectable_value(&mut self.mgmt.svc_filter, SvcFilter::All, "All");
                ui.selectable_value(&mut self.mgmt.svc_filter, SvcFilter::Running, "Running");
                ui.selectable_value(&mut self.mgmt.svc_filter, SvcFilter::Stopped, "Stopped");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption(format!("{running} running · {} stopped · {total} total", total - running)));
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| match &selected {
                None => {
                    ui.label(muted("Select a service to start, stop, restart or change how it starts."));
                }
                Some(s) => {
                    let protected = service_protected(&s.name);
                    ui.label(semi(&s.display));
                    ui.label(caption(&s.name));
                    ui.add_space(8.0);
                    let can = !protected && !busy;
                    let is_running = s.state == "Running";
                    for (op, enabled) in [(SvcOp::Start, !is_running), (SvcOp::Stop, is_running), (SvcOp::Restart, is_running)] {
                        let ic = match op {
                            SvcOp::Start => icon::PLAY,
                            SvcOp::Stop => icon::STOP,
                            SvcOp::Restart => icon::ARROWS_CLOCKWISE,
                        };
                        if ui.add_enabled(can && enabled, egui::Button::new(format!("{ic}  {}", op.label()))).clicked() {
                            pending = Some(Confirm {
                                title: format!("{} service?", op.label()),
                                lines: vec![
                                    (format!("{} \"{}\" ({})?", op.label(), s.display, s.name), TEXT()),
                                    ("Programs that rely on this service may stop working until it runs again.".to_owned(), MUTED()),
                                ],
                                button: op.label().to_owned(),
                                danger: op != SvcOp::Start,
                                action: Pending::Service(s.name.clone(), op),
                            });
                        }
                    }
                    ui.add_space(12.0);
                    ui.label(muted("Start type"));
                    egui::ComboBox::from_id_salt("svc_start").selected_text(self.mgmt.svc_start.label()).show_ui(ui, |ui| {
                        for t in [StartType::Automatic, StartType::Manual, StartType::Disabled] {
                            ui.selectable_value(&mut self.mgmt.svc_start, t, t.label());
                        }
                    });
                    if ui.add_enabled(can, egui::Button::new("Apply…")).clicked() {
                        let t = self.mgmt.svc_start;
                        let mut lines = vec![(format!("Set \"{}\" to start {}?", s.display, t.label().to_lowercase()), TEXT())];
                        if t == StartType::Disabled {
                            lines.push(("A disabled service cannot be started by Windows or by other programs.".to_owned(), AMBER()));
                        }
                        pending = Some(Confirm {
                            title: "Change start type?".to_owned(),
                            lines,
                            button: format!("Set to {}", t.label()),
                            danger: t == StartType::Disabled,
                            action: Pending::StartType(s.name.clone(), t),
                        });
                    }
                    if protected {
                        pill(ui, Some(icon::LOCK_SIMPLE), "Protected Windows service", AMBER());
                    }
                    if ui
                        .button(format!("{}  Explain this", icon::SPARKLE))
                        .on_hover_text("Ask Chat what this service is and whether to worry")
                        .clicked()
                    {
                        explain_svc = Some(crate::explain::service(s));
                    }
                }
            });
            if let Some(s) = &selected {
                if !s.description.is_empty() {
                    ui.add(egui::Label::new(caption(&s.description)).wrap());
                }
            }
        });
        if pending.is_some() {
            self.mgmt.confirm = pending;
        }

        let mut clicked: Option<String> = None;
        let h = (ui.available_height() - 8.0).max(240.0);
        let sel = self.mgmt.svc_selected.clone();
        TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(h)
            // Minimum widths fit a 1024 pt wide window; wider windows grow the display name column.
            .column(Column::remainder().at_least(180.0).clip(true))
            .column(Column::exact(140.0).clip(true))
            .column(Column::exact(104.0))
            .column(Column::exact(92.0))
            .column(Column::exact(130.0).clip(true))
            .header(34.0, |mut hd| {
                hd.col(|ui| table_head(ui, "Display name", false));
                hd.col(|ui| table_head(ui, "Service", false));
                hd.col(|ui| table_head(ui, "Status", false));
                hd.col(|ui| table_head(ui, "Start type", false));
                hd.col(|ui| table_head(ui, "Log on as", false));
            })
            .body(|body| {
                body.rows(34.0, list.len(), |mut row| {
                    let s = &list[row.index()];
                    row.set_selected(sel.as_deref() == Some(s.name.as_str()));
                    row.col(|ui| {
                        let protected = service_protected(&s.name);
                        row_icon(ui, if protected { icon::LOCK_SIMPLE } else { icon::GEAR_SIX }, if protected { AMBER() } else { MUTED() });
                        cell_text(ui, RichText::new(&s.display).color(TEXT()), &s.description);
                    });
                    row.col(|ui| cell_text(ui, num(&s.name).color(MUTED()), &s.path));
                    row.col(|ui| {
                        let c = state_color(&s.state);
                        pill(ui, Some(if s.state == "Running" { icon::PLAY_CIRCLE } else { icon::STOP_CIRCLE }), &s.state, c);
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(&s.start).color(if s.start == "Disabled" { FAINT() } else { TEXT() }));
                    });
                    row.col(|ui| cell_text(ui, muted(&s.account), &s.account));
                    if row.response().clicked() {
                        clicked = Some(s.name.clone());
                    }
                });
            });
        if let Some(n) = clicked {
            if let Some(s) = all.iter().find(|s| s.name == n) {
                self.mgmt.svc_start = match s.start.as_str() {
                    "Auto" => StartType::Automatic,
                    "Disabled" => StartType::Disabled,
                    _ => StartType::Manual,
                };
            }
            self.mgmt.svc_selected = Some(n);
        }
        if let Some(f) = explain_svc {
            self.explain(f);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Event logs
    // -----------------------------------------------------------------------------------------

    pub(crate) fn events_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        let key = (self.mgmt.ev_log, self.mgmt.ev_range);
        if self.mgmt.events_for != Some(key) && !self.mgmt.events.loading() {
            self.mgmt.events_for = Some(key);
            self.mgmt.ev_selected = None;
            self.mgmt.events.data = None;
            self.mgmt.events.start(ctx, move || imp::load_events(key.0, key.1));
        }
        let busy = self.mgmt.events.loading();
        let mut refresh = false;
        let mut analyze = false;
        page_header(ui, icon::LIST_MAGNIFYING_GLASS, "Event Logs", "Recent errors and warnings from the Windows event logs", |ui| {
            refresh = refresh_button(ui, busy);
            if ui
                .button(format!("{}  Analyze crashes", icon::SPARKLE))
                .on_hover_text("Read recent crashes, blue screens and reliability history (read-only) and ask Chat for the likely cause")
                .clicked()
            {
                analyze = true;
            }
        });
        if analyze {
            self.analyze_crashes();
        }
        if refresh {
            self.mgmt.events.start(ctx, move || imp::load_events(key.0, key.1));
        }

        let events: Vec<Event> = self.mgmt.events.ok().cloned().unwrap_or_default();
        let count = |l: Level| events.iter().filter(|e| e.level == l).count();
        let security = self.mgmt.ev_log == LogName::Security;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("Log"));
                for l in [LogName::System, LogName::Application, LogName::Security] {
                    ui.selectable_value(&mut self.mgmt.ev_log, l, l.label());
                }
                ui.add_space(16.0);
                ui.label(muted("Range"));
                ui.selectable_value(&mut self.mgmt.ev_range, Range::Day, "24 hours");
                ui.selectable_value(&mut self.mgmt.ev_range, Range::Week, "7 days");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.mgmt.ev_source)
                            .hint_text("Filter by source")
                            .desired_width(200.0)
                            .margin(egui::Margin::symmetric(4, 2)),
                    );
                    ui.label(RichText::new(icon::FUNNEL).color(MUTED()));
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                let levels: &[(usize, Level)] =
                    if security { &[(3, Level::AuditFailure)] } else { &[(0, Level::Critical), (1, Level::Error), (2, Level::Warning)] };
                for &(i, l) in levels {
                    let on = self.mgmt.ev_levels[i];
                    let c = level_color(l);
                    let text = RichText::new(format!("{}  {}  {}", level_icon(l), l.label(), count(l)))
                        .color(if on { c } else { FAINT() })
                        .family(theme::semibold_family());
                    let b = egui::Button::new(text)
                        .fill(if on { c.gamma_multiply(0.14) } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::new(1.0_f32, if on { c.gamma_multiply(0.5) } else { theme::BORDER() }))
                        .corner_radius(14);
                    if ui.add(b).clicked() {
                        self.mgmt.ev_levels[i] = !on;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if events.len() >= crate::manage::MAX_EVENTS {
                        format!("Newest {} events · {}", events.len(), self.mgmt.ev_range.label().to_lowercase())
                    } else {
                        format!("{} events · {}", events.len(), self.mgmt.ev_range.label().to_lowercase())
                    };
                    ui.label(caption(label));
                });
            });
        });

        if let Some(e) = self.mgmt.events.err() {
            error_card(ui, &format!("{} log", self.mgmt.ev_log.label()), e);
            return;
        }
        if busy && events.is_empty() {
            loading(ui, &format!("Reading the {} log…", self.mgmt.ev_log.label()));
            return;
        }
        let src = self.mgmt.ev_source.trim().to_lowercase();
        let levels = self.mgmt.ev_levels;
        let shown: Vec<(usize, &Event)> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let i = match e.level {
                    Level::Critical => 0,
                    Level::Error => 1,
                    Level::Warning => 2,
                    Level::AuditFailure => 3,
                };
                levels[i] && contains_ci(&e.source, &src)
            })
            .collect();
        if shown.is_empty() {
            card(ui, |ui| {
                crate::graphics::spot(ui, "empty-search", 120.0);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::CHECK_CIRCLE).size(18.0).color(GREEN()));
                        ui.label(muted("No matching events in this range."));
                    });
                });
            });
            return;
        }

        let mut explain: Option<crate::explain::Facts> = None;
        if let Some(ev) = self.mgmt.ev_selected.and_then(|i| events.get(i)) {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    pill(ui, Some(level_icon(ev.level)), ev.level.label(), level_color(ev.level));
                    ui.label(semi(&ev.source));
                    let ago = (crate::cmd::now_unix() - ev.ts).max(0);
                    let ago = if ago < 3600 {
                        format!("{} min ago", ago / 60)
                    } else if ago < 86_400 {
                        format!("{} h ago", ago / 3600)
                    } else {
                        format!("{} days ago", ago / 86_400)
                    };
                    ui.label(caption(format!("Event {} · {} · {ago}", ev.id, ev.time)));
                });
                ui.add(
                    egui::Label::new(RichText::new(if ev.message.is_empty() { "(no message text)" } else { &ev.message }).color(TEXT()))
                        .wrap(),
                );
                if ui
                    .button(format!("{}  Explain this", icon::SPARKLE))
                    .on_hover_text("Ask Chat what this entry means and whether to worry")
                    .clicked()
                {
                    explain = Some(crate::explain::event(ev));
                }
            });
        }
        if let Some(f) = explain {
            self.explain(f);
        }

        let mut clicked = None;
        let h = (ui.available_height() - 8.0).max(200.0);
        let sel = self.mgmt.ev_selected;
        TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(h)
            .column(Column::exact(150.0))
            .column(Column::exact(130.0))
            .column(Column::exact(230.0).clip(true))
            .column(Column::exact(70.0))
            .column(Column::remainder().at_least(200.0).clip(true))
            .header(34.0, |mut hd| {
                hd.col(|ui| table_head(ui, "Time", false));
                hd.col(|ui| table_head(ui, "Level", false));
                hd.col(|ui| table_head(ui, "Source", false));
                hd.col(|ui| table_head(ui, "ID", true));
                hd.col(|ui| {
                    ui.add_space(8.0);
                    table_head(ui, "Message", false);
                });
            })
            .body(|body| {
                body.rows(34.0, shown.len(), |mut row| {
                    let (i, e) = shown[row.index()];
                    row.set_selected(sel == Some(i));
                    row.col(|ui| {
                        ui.add_space(4.0);
                        ui.label(num(&e.time).color(MUTED()));
                    });
                    row.col(|ui| pill(ui, Some(level_icon(e.level)), e.level.label(), level_color(e.level)));
                    row.col(|ui| cell_text(ui, RichText::new(e.source.replace("Microsoft-Windows-", "")).color(TEXT()), &e.source));
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            theme::num_cell(ui, e.id.to_string(), MUTED());
                        });
                    });
                    row.col(|ui| {
                        ui.add_space(8.0);
                        cell_text(ui, muted(&e.message), "");
                    });
                    if row.response().clicked() {
                        clicked = Some(i);
                    }
                });
            });
        if let Some(i) = clicked {
            self.mgmt.ev_selected = if sel == Some(i) { None } else { Some(i) };
        }
    }

    // -----------------------------------------------------------------------------------------
    // Scheduled tasks
    // -----------------------------------------------------------------------------------------

    pub(crate) fn tasks_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.mgmt.tasks.ensure(ctx, imp::load_tasks);
        let busy = self.mgmt.tasks.loading() || self.mgmt.ops.running > 0;
        let mut refresh = false;
        page_header(
            ui,
            icon::CALENDAR_DOTS,
            "Scheduled Tasks",
            "Task Scheduler jobs; tasks that run from Temp, AppData or Downloads are flagged",
            |ui| {
                refresh = refresh_button(ui, busy);
            },
        );
        if refresh {
            self.mgmt.tasks.start(ctx, imp::load_tasks);
        }
        if let Some(e) = self.mgmt.tasks.err() {
            error_card(ui, "Could not list scheduled tasks", e);
            return;
        }
        let Some(all) = self.mgmt.tasks.ok() else {
            loading(ui, "Reading scheduled tasks…");
            return;
        };
        let flagged = all.iter().filter(|t| t.flag.is_some()).count();
        let enabled = all.iter().filter(|t| t.enabled).count();
        let third_party = all.iter().filter(|t| !t.is_microsoft()).count();
        let q = self.mgmt.task_search.trim().to_lowercase();
        let (only_flagged, hide_ms) = (self.mgmt.task_flagged, self.mgmt.task_hide_ms);
        let list: Vec<Task> = all
            .iter()
            .filter(|t| !only_flagged || t.flag.is_some())
            .filter(|t| !hide_ms || !t.is_microsoft())
            .filter(|t| contains_ci(&t.path, &q) || contains_ci(&t.author, &q) || contains_ci(t.action.as_str(), &q))
            .cloned()
            .collect();
        let selected = self.mgmt.task_selected.as_ref().and_then(|p| all.iter().find(|t| &t.path == p)).cloned();
        let total = all.len();

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 3, 250.0, 3, |ui, k| {
                let (c2, v) = if flagged > 0 { (AMBER(), "Run from Temp / AppData") } else { (GREEN(), "None found") };
                if k == 0 {
                    stat_tile(
                        ui,
                        icon::CALENDAR_DOTS,
                        ACCENT(),
                        "Tasks",
                        &total.to_string(),
                        &format!("{enabled} enabled · {} disabled", total - enabled),
                    );
                } else if k == 1 {
                    stat_tile(ui, icon::USERS, VIOLET(), "Not from Microsoft", &third_party.to_string(), "Added by apps or users");
                } else if k == 2 {
                    stat_tile(ui, icon::WARNING, c2, "Flagged", &flagged.to_string(), v);
                }
            });
        });

        let mut pending: Option<Confirm> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::MAGNIFYING_GLASS).color(MUTED()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.mgmt.task_search)
                        .hint_text("Search name, author or action")
                        .desired_width(260.0)
                        .margin(egui::Margin::symmetric(4, 2)),
                );
                ui.add_space(12.0);
                ui.toggle_value(&mut self.mgmt.task_flagged, format!("{}  Flagged only", icon::WARNING));
                ui.toggle_value(&mut self.mgmt.task_hide_ms, format!("{}  Hide Microsoft tasks", icon::EYE_SLASH));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption(format!("{} of {total} shown", list.len())));
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| match &selected {
                None => {
                    ui.label(muted("Select a task to enable or disable it."));
                }
                Some(t) => {
                    ui.label(semi(t.name()));
                    ui.label(caption(if t.folder() == "\\" { "root folder" } else { t.folder() }));
                    ui.add_space(8.0);
                    let (label, ic, enable) = if t.enabled { ("Disable", icon::PAUSE, false) } else { ("Enable", icon::PLAY, true) };
                    let blocked = !enable && crate::manage::task_protected(&t.path);
                    if blocked {
                        ui.label(caption("Protected: disabling it would weaken updates or security."));
                    }
                    if ui.add_enabled(!busy && !blocked, egui::Button::new(format!("{ic}  {label}…"))).clicked() {
                        let mut lines = vec![(format!("{label} the task \"{}\"?", t.path), TEXT())];
                        if t.is_microsoft() {
                            lines.push((
                                "This is a Windows task. Disabling it can stop maintenance, updates or security features.".to_owned(),
                                AMBER(),
                            ));
                        }
                        lines.push((format!("Runs: {}", t.action), FAINT()));
                        pending = Some(Confirm {
                            title: format!("{label} task?"),
                            lines,
                            button: label.to_owned(),
                            danger: !enable,
                            action: Pending::Task(t.path.clone(), enable),
                        });
                    }
                    if let Some(f) = t.flag {
                        pill(ui, Some(icon::WARNING), f, AMBER());
                    }
                }
            });
            if let Some(t) = &selected {
                ui.add(
                    egui::Label::new(caption(format!(
                        "Action: {}   ·   Run as: {}   ·   Last run: {} (result {})",
                        t.action, t.run_as, t.last_run, t.last_result
                    )))
                    .wrap(),
                );
            }
        });
        if pending.is_some() {
            self.mgmt.confirm = pending;
        }

        let mut clicked = None;
        let h = (ui.available_height() - 8.0).max(200.0);
        let sel = self.mgmt.task_selected.clone();
        TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(h)
            // Minimum widths fit a 1024 pt wide window; wider windows grow the task column.
            .column(Column::remainder().at_least(170.0).clip(true))
            .column(Column::exact(90.0))
            .column(Column::exact(136.0).clip(true))
            .column(Column::exact(130.0).clip(true))
            .column(Column::exact(170.0).clip(true))
            .header(34.0, |mut hd| {
                hd.col(|ui| table_head(ui, "Task", false));
                hd.col(|ui| table_head(ui, "Status", false));
                hd.col(|ui| table_head(ui, "Next run", false));
                hd.col(|ui| table_head(ui, "Author", false));
                hd.col(|ui| table_head(ui, "Action", false));
            })
            .body(|body| {
                body.rows(34.0, list.len(), |mut row| {
                    let t = &list[row.index()];
                    row.set_selected(sel.as_deref() == Some(t.path.as_str()));
                    row.col(|ui| {
                        match t.flag {
                            Some(f) => {
                                ui.add_space(4.0);
                                ui.label(RichText::new(icon::WARNING).size(15.0).color(AMBER())).on_hover_text(f);
                            }
                            None => row_icon(ui, icon::CALENDAR_BLANK, if t.is_microsoft() { FAINT() } else { MUTED() }),
                        }
                        cell_text(ui, RichText::new(t.name()).color(if t.enabled { TEXT() } else { MUTED() }), &t.path);
                    });
                    row.col(|ui| {
                        let state = if t.enabled { t.status.as_str() } else { "Disabled" };
                        pill(ui, None, state, state_color(state));
                    });
                    row.col(|ui| cell_text(ui, num(&t.next_run).color(MUTED()), ""));
                    row.col(|ui| cell_text(ui, muted(&t.author), &t.author));
                    row.col(|ui| {
                        cell_text(
                            ui,
                            num(t.action.as_str()).color(if t.flag.is_some() { AMBER() } else { MUTED() }).size(theme::CAPTION),
                            t.action.as_str(),
                        )
                    });
                    if row.response().clicked() {
                        clicked = Some(t.path.clone());
                    }
                });
            });
        if clicked.is_some() {
            self.mgmt.task_selected = clicked;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Reports
    // -----------------------------------------------------------------------------------------

    fn report_data(&self) -> ReportData {
        let (y, mo, d, h, mi) = crate::cmd::civil(crate::cmd::now_unix() + crate::cmd::local_offset_secs());
        let mut by_cpu = self.sampler.rows.clone();
        by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        let mut by_mem = self.sampler.rows.clone();
        by_mem.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes));
        ReportData {
            generated: format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"),
            file_stamp: format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}"),
            inventory: self.mgmt.inventory.ok().cloned(),
            software: self.mgmt.software.ok().cloned(),
            patches: self.mgmt.patches.ok().cloned(),
            score: self.scan.score(),
            checks: self.scan.results.iter().flatten().cloned().collect(),
            top_cpu: by_cpu.into_iter().take(5).collect(),
            top_mem: by_mem.into_iter().take(5).collect(),
            cpu: self.sampler.total_cpu,
            mem_used: self.sampler.mem_used,
            mem_total: self.sampler.mem_total,
            disks: self.sampler.disk_rows.clone(),
            uptime: fmt_uptime(self.sampler.uptime_secs),
        }
    }

    pub(crate) fn reports_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_header(ui, icon::FILE_TEXT, "Reports", "A system health report you can keep, print or share", |_| {});
        let m = &self.mgmt;
        let sources: [(&str, &str, &str, bool, Option<&str>); 5] = [
            (
                "Hardware and OS inventory",
                icon::DESKTOP_TOWER,
                "CPU, memory, disks and health, GPU, BIOS, network",
                m.inventory.ok().is_some(),
                m.inventory.err(),
            ),
            (
                "Installed software",
                icon::PACKAGE,
                "Name, version, publisher, install date, size",
                m.software.ok().is_some(),
                m.software.err(),
            ),
            ("Patches", icon::BANDAIDS, "Installed updates and last update date", m.patches.ok().is_some(), m.patches.err()),
            ("Security score", icon::SHIELD_CHECK, "All security checks with their results", !self.scan.running(), None),
            ("Top consumers", icon::CHART_BAR, "Live CPU and memory leaders, drive space", !self.sampler.rows.is_empty(), None),
        ];
        let working = self.mgmt.report_wanted || self.mgmt.report.loading();
        let mut export = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
    if k == 0 {
                card_eq(ui, "rep", 0, |ui| {
                    ui.horizontal(|ui| {
                        theme::icon_badge(ui, icon::FILE_HTML, ACCENT(), 40.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(theme::h2("System health report"));
                            ui.label(caption("HTML (opens in your browser) plus a CSV for Excel"));
                        });
                    });
                    ui.add_space(4.0);
                    for (title, ic, sub, ready, err) in sources {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(ic).size(18.0).color(MUTED()));
                            // Status pill first on the right, so a long caption wraps before it instead of running under it.
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                match (ready, err) {
                                    (_, Some(_)) => pill(ui, Some(icon::WARNING), "Unavailable", AMBER()),
                                    (true, _) => pill(ui, Some(icon::CHECK_CIRCLE), "Ready", GREEN()),
                                    (false, _) => pill(ui, Some(icon::CIRCLE_NOTCH), "Collected on export", MUTED()),
                                };
                                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.label(semi(title));
                                    ui.add(egui::Label::new(caption(sub)).wrap());
                                });
                            });
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, !working, format!("{}  Export report", icon::EXPORT)).clicked() {
                            export = true;
                        }
                        if working {
                            crate::theme::spinner(ui);
                            ui.label(muted("Collecting data…"));
                        }
                    });
                });
    } else if k == 1 {
                card_eq(ui, "rep", 1, |ui| {
                    ui.horizontal(|ui| {
                        theme::icon_badge(ui, icon::FOLDER_OPEN, TEAL(), 40.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(theme::h2("Saved to"));
                            ui.label(caption("Documents › Windows Toolbox Reports"));
                        });
                    });
                    match &self.mgmt.report.data {
                        Some(Ok(w)) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon::CHECK_CIRCLE).size(18.0).color(GREEN()));
                                ui.label(semi(format!("Report saved at {}", self.mgmt.report.loaded_at.clone().unwrap_or_default())));
                            });
                            for p in [&w.html, &w.csv] {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(icon::FILE).color(MUTED()));
                                    ui.add(egui::Label::new(num(p.display().to_string()).color(MUTED())).truncate());
                                });
                            }
                            ui.horizontal(|ui| {
                                if ui.button(format!("{}  Open report", icon::ARROW_SQUARE_OUT)).clicked() {
                                    let _ = imp::open_path(&w.html);
                                }
                                if ui.button(format!("{}  Open folder", icon::FOLDER)).clicked() {
                                    if let Some(dir) = w.html.parent() {
                                        let _ = imp::open_path(dir);
                                    }
                                }
                            });
                        }
                        Some(Err(e)) => error_card(ui, "Export failed", e),
                        None => {
                            ui.label(muted("No report exported yet in this session."));
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(caption("Reports are written locally and never uploaded. Values are escaped, and CSV cells that start with = + - @ are prefixed so spreadsheets do not run them."));
                });

    }
});
        });
        // A preview of the headline numbers that go into the report.
        ui.label(theme::h2("Report preview"));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                let host = self.mgmt.inventory.ok().and_then(|i| Inventory::get(&i.system, "Computer name").map(str::to_owned));
                let (score, grade_txt, col) = match self.scan.score() {
                    Some(s) => (s.to_string(), crate::security::grade(s).to_owned(), crate::pages::score_color(s)),
                    None => ("…".to_owned(), "scanning".to_owned(), MUTED()),
                };
                let sw = self.mgmt.software.ok().map_or("—".to_owned(), |s| s.len().to_string());
                let (n, last) = self.mgmt.patches.ok().map_or(("—".to_owned(), String::new()), |p| {
                    (p.list.len().to_string(), p.last_install.clone().map_or(String::new(), |d| format!("newest {d}")))
                });
                if k == 0 {
                    stat_tile(
                        ui,
                        icon::DESKTOP_TOWER,
                        ACCENT(),
                        "Computer",
                        host.as_deref().unwrap_or("—"),
                        &self.mgmt.inventory.ok().map_or(String::new(), |i| fmt_bytes(i.mem_total) + " RAM"),
                    );
                } else if k == 1 {
                    stat_tile(ui, icon::SHIELD_CHECK, col, "Security score", &score, &grade_txt);
                } else if k == 2 {
                    stat_tile(ui, icon::PACKAGE, TEAL(), "Programs", &sw, "installed");
                } else if k == 3 {
                    stat_tile(ui, icon::BANDAIDS, VIOLET(), "Updates", &n, &last);
                }
            });
        });
        if export {
            self.start_report_export(ctx);
        }
    }

    /// Linux preview: open the uninstall confirmation for a screenshot.
    pub(crate) fn software_shot_ready(&mut self, name: &str, ctx: &egui::Context) -> bool {
        if name != "software-uninstall" {
            return true;
        }
        self.mgmt.software.ensure_ttl(ctx, CACHE_TTL, crate::manage::imp::load_software);
        self.mgmt.software.poll();
        if self.mgmt.confirm.is_some() {
            return true;
        }
        let Some(list) = self.mgmt.software.ok() else { return false };
        let Some(p) = list.iter().find(|p| p.name.starts_with("Google Chrome")).cloned() else { return false };
        match crate::manage::imp::plan_uninstall(&p) {
            Ok(plan) => {
                let mut lines = vec![
                    (format!("Start the uninstaller for {} {}?", p.name, p.version), crate::theme::TEXT()),
                    ("The program's own uninstaller opens; nothing is removed until you confirm there.".to_owned(), crate::theme::MUTED()),
                    ("This exact command will run:".to_owned(), crate::theme::MUTED()),
                    (plan.command_line(), crate::theme::FAINT()),
                ];
                if plan.signature != crate::safety::FileSig::NotChecked {
                    lines.push((format!("Signature: {}", plan.signature.label()), crate::theme::MUTED()));
                }
                for w in &plan.warnings {
                    lines.push((format!("{} {w}", crate::icons::WARNING), crate::theme::AMBER()));
                }
                self.mgmt.confirm = Some(Confirm {
                    title: "Uninstall program?".to_owned(),
                    lines,
                    button: "Start uninstaller".to_owned(),
                    danger: true,
                    action: Pending::Uninstall(p.name.clone(), plan),
                });
                true
            }
            Err(_) => false,
        }
    }

    /// Loads whatever the report still needs, then writes and opens it (see `poll_mgmt`).
    pub(crate) fn start_report_export(&mut self, ctx: &egui::Context) {
        let m = &mut self.mgmt;
        m.inventory.ensure_ttl(ctx, CACHE_TTL, imp::load_inventory);
        m.software.ensure_ttl(ctx, CACHE_TTL, imp::load_software);
        m.patches.ensure(ctx, imp::load_patches);
        m.report_wanted = true;
        self.status = "Collecting data for the report…".to_owned();
    }

    // -----------------------------------------------------------------------------------------
    // Confirmation dialog for management actions
    // -----------------------------------------------------------------------------------------

    pub(crate) fn mgmt_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.mgmt.confirm else { return };
        let mut go = false;
        let mut close = false;
        egui::Window::new(theme::h2(&c.title))
            .collapsible(false)
            .resizable(false)
            .max_width(520.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                for (line, color) in &c.lines {
                    ui.add(egui::Label::new(RichText::new(line).color(*color)).wrap());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new(&c.button).color(theme::ON_ACCENT()).family(theme::semibold_family()))
                        .fill(if c.danger { RED().gamma_multiply(0.75) } else { ACCENT().gamma_multiply(0.9) });
                    if ui.add(b).clicked() {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                ui.add_space(2.0);
                let _ = ui.allocate_exact_size(Vec2::new(420.0, 0.0), Sense::hover());
            });
        if go {
            if let Some(c) = self.mgmt.confirm.take() {
                let ops = &mut self.mgmt.ops;
                match c.action {
                    Pending::Uninstall(name, plan) => ops.run(ctx, Reload::Software, move || imp::uninstall(&plan, &name)),
                    Pending::Service(name, op) => {
                        self.status = format!("{} {name}…", op.label());
                        ops.run(ctx, Reload::Services, move || imp::service_control(&name, op));
                    }
                    Pending::StartType(name, t) => ops.run(ctx, Reload::Services, move || imp::service_set_start(&name, t)),
                    Pending::Task(path, enable) => ops.run(ctx, Reload::Tasks, move || imp::task_set_enabled(&path, enable)),
                }
            }
        } else if close {
            self.mgmt.confirm = None;
        }
    }
}

/// "12th Gen Intel(R) Core(TM) i7-12700H" -> "Core i7-12700H" for the summary tile.
fn short_cpu(model: &str) -> String {
    let mut s = model.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    if let Some(i) = s.find(" @") {
        s.truncate(i);
    }
    for junk in ["Intel ", "AMD ", " CPU", " Processor", " with Radeon Graphics", " w/ Radeon Graphics"] {
        s = s.replace(junk, " ");
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.find("Gen ") {
        Some(i) if s[..i].ends_with("th ") || s[..i].ends_with("nd ") || s[..i].ends_with("rd ") || s[..i].ends_with("st ") => {
            s[i + 4..].to_owned()
        }
        _ => s,
    }
}

fn section_title(ui: &mut Ui, ic: &str, color: Color32, title: &str) {
    ui.horizontal(|ui| {
        theme::icon_badge(ui, ic, color, 28.0);
        ui.label(theme::h2(title));
    });
}
