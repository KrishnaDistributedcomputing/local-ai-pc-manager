//! Dashboard, Browsers, Processes and System Monitor pages.

#![forbid(unsafe_code)]
use crate::icons as icon;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, RichText, Sense, Stroke, Ui, Vec2};
use egui_extras::{Column, TableBuilder};

use crate::procs::{
    self, disk_card_view, fmt_bps, fmt_bytes, fmt_uptime, format_dashboard_subtitle_state, net_card_view, DiskCardView, NetCardView,
    Priority, ProcRow, Protection, Sample,
};
use crate::security::{self, grade};
use crate::theme::{
    self, caption, card, card_eq, chart, gauge, h2, hbar, icon_badge, level_color, muted, num, page_title, pill, semi, sparkline,
    usage_bar, Series, ACCENT, AMBER, BORDER, CARD, CARD_HOVER, GREEN, MUTED, RED, TEAL, TEXT, TRACK, VIOLET,
};
use crate::{App, SortBy, Tab};

pub fn score_color(score: u32) -> Color32 {
    if score >= 85 {
        GREEN()
    } else if score >= 65 {
        AMBER()
    } else {
        RED()
    }
}

#[derive(Clone, Copy)]
enum TopKey {
    Cpu,
    Memory,
}

fn top_n(rows: &[ProcRow], n: usize, key: TopKey) -> Vec<ProcRow> {
    let mut rows = rows.to_vec();
    match key {
        TopKey::Cpu => rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu)),
        TopKey::Memory => rows.sort_by_key(|a| std::cmp::Reverse(a.mem_bytes)),
    }
    rows.truncate(n);
    rows
}

fn history_of(h: &std::collections::VecDeque<Sample>, f: impl Fn(&Sample) -> f64) -> Vec<f32> {
    h.iter().map(|s| f(s) as f32).collect()
}

fn fmt_pct(v: f64) -> String {
    format!("{v:.0}%")
}

fn fmt_mem(v: f64) -> String {
    fmt_bytes(v as u64)
}

fn fmt_rate(v: f64) -> String {
    fmt_bps(v)
}

impl App {
    /// The most common tasks, one click away from the Dashboard.
    fn quick_actions(&mut self, ui: &mut Ui) {
        let actions: [(&str, &str, &str, Tab); 5] = [
            (icon::LIST_BULLETS, "Find what is using CPU", "Open Processes sorted by CPU", Tab::Processes),
            (icon::NETWORK, "See network connections", "Which programs are talking to the network", Tab::Network),
            (icon::PLAY_CIRCLE, "Manage startup entries", "Programs that start with Windows", Tab::Autoruns),
            (icon::SHIELD_CHECK, "Check security", "Read-only security checks and score", Tab::Security),
            (icon::FILE_TEXT, "Create a report", "Save a snapshot of this PC", Tab::Reports),
        ];
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            ui.label(caption("Quick actions"));
            for (ic, label, tip, tab) in actions {
                let text = format!("{ic}  {label}");
                if ui
                    .add(egui::Button::new(RichText::new(text).size(13.5)).fill(CARD()).stroke(Stroke::new(1.0_f32, BORDER())))
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.tab = tab;
                }
            }
        });
    }

    // ------------------------------------------------------------------ Dashboard

    pub(crate) fn dashboard_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        let s = &self.sampler;
        page_title(ui, icon::SQUARES_FOUR, "Dashboard", &format_dashboard_subtitle_state(s.cpu_brand_ready, &s.cpu_brand, s.uptime_secs));

        let mut open_security = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                match self.scan.score() {
                    Some(score) => {
                        let col = score_color(score);
                        gauge(ui, "dash_sec", score as f32 / 100.0, col, &score.to_string(), "out of 100", 96.0);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.add_space(14.0);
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
                            ui.label(caption(if self.scan.running() {
                                format!("Scanning… {}/{} checks done", self.scan.done(), security::Scan::titles().count())
                            } else {
                                "Read-only checks of Defender, firewall, updates, startup items and more.".to_owned()
                            }));
                        });
                    }
                    None => {
                        crate::theme::spinner(ui);
                        ui.label(muted("Running security checks…"));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(format!("View details  {}", icon::ARROW_RIGHT)).clicked() {
                        open_security = true;
                    }
                });
            });
        });
        if open_security {
            self.tab = Tab::Security;
        }

        // Gauges
        let h = &s.history;
        let net_hist = history_of(h, |p| p.net_down + p.net_up);
        let net_peak = net_hist.iter().copied().fold(1_048_576.0_f32, f32::max);
        let disk_hist = history_of(h, |p| p.disk_io);
        let disk_peak = disk_hist.iter().copied().fold(1_048_576.0_f32, f32::max);
        let disk_view = disk_card_view(s.disks_ready, &s.disk_rows, &self.system_drive);
        let net_view = net_card_view(s.net_ready, s.net_down_bps, s.net_up_bps);
        let mem_frac = if s.mem_total == 0 { 0.0 } else { s.mem_used as f32 / s.mem_total as f32 };

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                if k == 0 {
                    let (cpu_frac, cpu_value, cpu_sub, cpu_col) = if s.cpu_ready {
                        (
                            s.total_cpu / 100.0,
                            format!("{:.0}%", s.total_cpu),
                            format!("{} logical cores", s.per_core.len()),
                            level_color(s.total_cpu / 100.0),
                        )
                    } else {
                        (0.0, "—".to_owned(), "Measuring…".to_owned(), MUTED())
                    };
                    gauge_card(
                        ui,
                        "g_cpu",
                        icon::CPU,
                        "CPU usage",
                        cpu_frac,
                        &cpu_value,
                        &cpu_sub,
                        &history_of(h, |p| f64::from(p.cpu)),
                        100.0,
                        cpu_col,
                    );
                } else if k == 1 {
                    gauge_card(
                        ui,
                        "g_mem",
                        icon::MEMORY,
                        "Memory in use",
                        mem_frac,
                        &format!("{:.0}%", mem_frac * 100.0),
                        &format!("{} of {}", fmt_bytes(s.mem_used), fmt_bytes(s.mem_total)),
                        &history_of(h, |p| p.mem as f64),
                        s.mem_total as f32,
                        level_color(mem_frac),
                    );
                } else if k == 2 {
                    let (disk_frac, disk_value, disk_sub, disk_col) = match &disk_view {
                        DiskCardView::Loading => (0.0, "—".to_owned(), "Loading…".to_owned(), MUTED()),
                        DiskCardView::NoneFound => (0.0, "—".to_owned(), "No disk found".to_owned(), MUTED()),
                        DiskCardView::Ready { frac, value, sub } => (*frac, value.clone(), sub.clone(), level_color(*frac)),
                    };
                    gauge_card(
                        ui,
                        "g_disk",
                        icon::HARD_DRIVES,
                        &format!("Disk {} used", self.system_drive),
                        disk_frac,
                        &disk_value,
                        &disk_sub,
                        &disk_hist,
                        disk_peak,
                        disk_col,
                    );
                } else if k == 3 {
                    let (net_frac, net_value, net_sub, net_col) = match &net_view {
                        NetCardView::Loading => (0.0, "—".to_owned(), "Measuring…".to_owned(), MUTED()),
                        NetCardView::Ready { value, sub } => {
                            let now = s.net_down_bps + s.net_up_bps;
                            let frac = (now as f32 / net_peak).clamp(0.0, 1.0);
                            (frac, value.clone(), sub.clone(), level_color(frac))
                        }
                    };
                    gauge_card(ui, "g_net", icon::WIFI_HIGH, "Network", net_frac, &net_value, &net_sub, &net_hist, net_peak, net_col);
                }
            });
        });

        self.quick_actions(ui);
        self.battery_tile(ui);
        self.insight_card(ui);
        crate::usage_ui::usage_section(ui, &self.usage, &mut self.usage_range, &crate::usage::Metric::ALL, "dash_usage");

        // Top consumers
        let mut jump = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                let rows = &self.sampler.rows;
                let total = self.sampler.mem_total.max(1) as f32;
                if k == 0 {
                    card_eq(ui, "pair1", 0, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::CPU, ACCENT(), 28.0);
                            ui.label(h2("Top 5 by CPU"));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Open Processes").clicked() {
                                    jump = top_n(rows, 1, TopKey::Cpu).first().map(|r| r.pid);
                                }
                            });
                        });
                        if !self.sampler.cpu_ready {
                            ui.label(muted("Measuring…"));
                        } else {
                            let top = top_n(rows, 5, TopKey::Cpu);
                            let scale = top.first().map_or(10.0, |r| r.cpu).max(10.0);
                            for r in &top {
                                ui.push_id(("topcpu", r.pid), |ui| {
                                    hbar(ui, &r.name, r.cpu / scale, &crate::procs::fmt_percent(r.cpu), level_color(r.cpu / 60.0));
                                });
                            }
                        }
                    });
                } else if k == 1 {
                    card_eq(ui, "pair1", 1, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::MEMORY, VIOLET(), 28.0);
                            ui.label(h2("Top 5 by memory"));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Open Processes").clicked() {
                                    jump = top_n(rows, 1, TopKey::Memory).first().map(|r| r.pid);
                                }
                            });
                        });
                        let top = top_n(rows, 5, TopKey::Memory);
                        let scale = top.first().map_or(1, |r| r.mem_bytes).max(1) as f32;
                        for r in &top {
                            ui.push_id(("topmem", r.pid), |ui| {
                                hbar(
                                    ui,
                                    &r.name,
                                    r.mem_bytes as f32 / scale,
                                    &fmt_bytes(r.mem_bytes),
                                    level_color(r.mem_bytes as f32 / total * 5.0),
                                );
                            });
                        }
                    });
                }
            });
        });
        ui.label(caption("Disk gauge = space used on the system drive (sparkline shows disk I/O). Network gauge = current throughput vs. the busiest moment of the last 60 s."));
        if let Some(pid) = jump {
            self.jump_to_process(pid);
        }
    }

    // ------------------------------------------------------------------ Browsers

    pub(crate) fn browsers_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_title(ui, icon::GLOBE_SIMPLE, "Launch", "Browsers and Microsoft Office, one click away");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(semi("Open this address"));
                ui.label(caption("optional"));
                ui.add_space(8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.url)
                        .hint_text("example.com")
                        .desired_width(ui.available_width().min(460.0))
                        .margin(Vec2::new(10.0, 7.0)),
                );
            });
        });
        if self.browsers.is_empty() && self.icon_rx.is_none() {
            card(ui, |ui| {
                ui.label("No supported browsers (Edge, Chrome, Firefox, Brave) were found.");
            });
        }
        let mut launch = None;
        let with_url = !self.url.trim().is_empty();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(16.0);
            for b in &self.browsers {
                let tex = self.browser_icons.get(b.name).and_then(Option::as_ref);
                if browser_tile(ui, b.name, tex, &b.path.display().to_string(), with_url) {
                    launch = Some(b.clone());
                }
            }
        });
        if let Some(b) = launch {
            self.status = match crate::browsers::launch(&b, &self.url) {
                Ok(()) => format!("Launched {}", b.name),
                Err(e) => format!("Could not launch {}: {e}", b.name),
            };
        }
        if ui.button(format!("{}  Rescan browsers and Office", icon::ARROWS_CLOCKWISE)).clicked() {
            self.browsers.clear();
            self.browser_icons.clear();
            self.office = crate::office::Suite::default();
            self.start_icon_load(ui.ctx());
        }
        self.office_ui(ui);
    }

    // ------------------------------------------------------------------ Processes

    /// Sorted process rows, recomputed only when a new snapshot arrived or the sort changed.
    pub(crate) fn sorted_rows(&mut self) -> std::rc::Rc<Vec<ProcRow>> {
        if let Some((seq, sort, rows)) = &self.sorted_cache {
            if *seq == self.sample_seq && *sort == self.sort {
                return std::rc::Rc::clone(rows);
            }
        }
        let rows = std::rc::Rc::new(self.sorted_rows_uncached());
        self.sorted_cache = Some((self.sample_seq, self.sort, std::rc::Rc::clone(&rows)));
        rows
    }

    fn sorted_rows_uncached(&self) -> Vec<ProcRow> {
        let mut rows = self.sampler.rows.clone();
        match self.sort {
            SortBy::Cpu => rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu)),
            SortBy::Memory => rows.sort_by_key(|a| std::cmp::Reverse(a.mem_bytes)),
            SortBy::Disk => rows.sort_by(|a, b| b.disk_bps.total_cmp(&a.disk_bps)),
        }
        rows
    }

    pub(crate) fn lower_priority(&mut self, ctx: &egui::Context, pid: u32, name: &str) {
        self.queue_set_priority(ctx, pid, name.to_owned(), procs::creation_time(pid), Priority::BelowNormal);
    }

    fn queue_set_priority(&mut self, ctx: &egui::Context, pid: u32, name: String, created: Option<u64>, prio: Priority) {
        if procs::protection(pid, &name) == Protection::Critical {
            self.status = format!("{name} (PID {pid}) is protected - priority left unchanged");
            return;
        }
        if self.proc_ops.running > 0 {
            self.status = "A process action is already running".to_owned();
            return;
        }
        self.status = format!("Changing priority of {name}…");
        self.proc_ops.run(ctx, crate::manage::Reload::Processes, move || {
            procs::set_priority(pid, &name, created, prio)?;
            Ok(format!("{name} (PID {pid}) priority set to {}", prio.label()))
        });
    }

    /// The Export snapshot button: both files into the snapshots folder, on a worker thread.
    fn export_snapshot(&mut self, ctx: &egui::Context) {
        if self.proc_ops.running > 0 {
            self.status = "A process action is already running".to_owned();
            return;
        }
        self.status = "Saving a snapshot of all processes…".to_owned();
        self.snapshot_exported = true;
        self.proc_ops.run(ctx, crate::manage::Reload::Nothing, || {
            let (w, dir) = crate::snapshot::export_default()?;
            let name =
                |p: Option<std::path::PathBuf>| p.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
            Ok(format!("Snapshot saved in {}: {} and {}", dir.display(), name(w.json), name(w.md)))
        });
    }

    pub(crate) fn processes_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_title(ui, icon::LIST_BULLETS, "Processes", "Live usage, refreshed every 2 seconds");
        let rows = self.sorted_rows();
        let selected_pid = self.selected.as_ref().map(|s| s.pid);
        let selected_row = selected_pid.and_then(|p| rows.iter().find(|r| r.pid == p)).cloned();
        let prot = selected_row.as_ref().map_or(Protection::None, |r| procs::protection(r.pid, &r.name));

        let (mut export_snapshot, mut open_snapshots) = (false, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("Sort by"));
                ui.selectable_value(&mut self.sort, SortBy::Cpu, "CPU");
                ui.selectable_value(&mut self.sort, SortBy::Memory, "Memory");
                ui.selectable_value(&mut self.sort, SortBy::Disk, "Disk I/O");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption(format!("{} processes", rows.len())));
                    ui.add_space(8.0);
                    if self.snapshot_exported
                        && ui.button("Open folder").on_hover_text("Open the folder with the exported snapshots").clicked()
                    {
                        open_snapshots = true;
                    }
                    if ui
                        .add_enabled(self.proc_ops.running == 0, egui::Button::new("Export snapshot"))
                        .on_hover_text(
                            "Save every running process as JSON and Markdown, for MCP clients and scripts to analyse (no command lines)",
                        )
                        .clicked()
                    {
                        export_snapshot = true;
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let busy = self.proc_ops.running > 0;
                let can_act = selected_row.is_some() && prot != Protection::Critical && !busy;
                match &selected_row {
                    Some(r) => {
                        ui.label(semi(format!("{}  ", r.name)));
                        ui.label(caption(format!("PID {}", r.pid)));
                        ui.add_space(8.0);
                        for p in [Priority::BelowNormal, Priority::Idle, Priority::Normal] {
                            if ui.add_enabled(can_act, egui::Button::new(format!("Set {}", p.label()))).clicked() {
                                let created = self.selected.as_ref().and_then(|s| s.created);
                                self.queue_set_priority(ui.ctx(), r.pid, r.name.clone(), created, p);
                            }
                        }
                        if crate::theme::danger_button(ui, can_act, "End process…")
                            .on_hover_text("End the selected program. Asks first.")
                            .clicked()
                        {
                            let created = self.selected.as_ref().and_then(|s| s.created);
                            self.confirm_kill = Some((r.pid, r.name.clone(), prot, created));
                        }
                        if ui
                            .button(format!("{}  Explain this", icon::SPARKLE))
                            .on_hover_text("Ask Chat what this process is, whether it is safe and whether to worry")
                            .clicked()
                        {
                            let same = rows.iter().filter(|x| x.name.eq_ignore_ascii_case(&r.name)).count();
                            let f = crate::explain::process(r, same, self.sampler.mem_total);
                            self.explain(f);
                        }
                        if prot == Protection::Critical {
                            pill(ui, Some(icon::WARNING), "Protected system process", AMBER());
                        }
                    }
                    None => {
                        ui.label(muted("Select a process to lower its priority or end it."));
                    }
                }
            });
        });

        if export_snapshot {
            self.export_snapshot(ui.ctx());
        }
        card(ui, |ui| {
            self.inspect_toolbar(ui);
            if let Some(r) = selected_row.as_ref() {
                ui.horizontal_wrapped(|ui| {
                    self.inspect_actions(ui, r.pid, &r.name, prot);
                });
            }
        });
        if open_snapshots {
            let dir = crate::snapshot::default_dir();
            self.status = if dir.is_dir() {
                match crate::cmd::open_report_path(&dir) {
                    Ok(()) => "Opened the snapshots folder".to_owned(),
                    Err(e) => e,
                }
            } else {
                "No snapshot has been saved yet".to_owned()
            };
        }

        let filtering = !self.insp.filter.trim().is_empty();
        // Keep the Rc when not filtering — cloning hundreds of ProcRow every frame was free CPU.
        let rows: std::rc::Rc<Vec<ProcRow>> = if filtering {
            std::rc::Rc::new(rows.iter().filter(|r| crate::inspect::matches_query(&r.name, r.pid, &self.insp.filter)).cloned().collect())
        } else {
            std::rc::Rc::clone(&rows)
        };
        // Prefer the rows the person can see (and a small lead) so Signature leaves "checking…"
        // quickly without a full-list WinVerifyTrust pass on the first paint.
        let sig_all: Vec<u32> = rows.iter().map(|r| r.pid).collect();
        let visible_guess = ((crate::inspect_page::visible_below(ui) - 8.0) / 32.0).ceil().max(8.0) as usize;
        let sig_prefer: Vec<u32> = rows.iter().take(visible_guess.saturating_add(4)).map(|r| r.pid).collect();
        self.ensure_signatures(ui.ctx(), &sig_prefer, &sig_all);
        if self.insp.tree {
            self.process_tree_table(ui);
        } else {
            let top: Vec<u32> = rows.iter().take(3).map(|r| r.pid).collect();
            let cpu_scale = rows.iter().map(|r| r.cpu).fold(25.0_f32, f32::max);
            let mem_scale = rows.iter().map(|r| r.mem_bytes).max().unwrap_or(1).max(1) as f32;
            let total_mem = self.sampler.mem_total.max(1) as f32;
            let sort = self.sort;
            let mut clicked = None;
            let sig_gen = self.insp.sig_cache_gen;
            if self.sig_label_cache.as_ref().is_none_or(|(g, _)| *g != sig_gen) {
                let map = self
                    .insp
                    .sig_cache
                    .iter()
                    .map(|(&pid, sg)| {
                        (
                            pid,
                            (
                                sg.status.label().to_owned(),
                                crate::inspect_page::sig_color(sg.status),
                                sg.status.is_warning(),
                                crate::inspect_page::sig_text(sg),
                            ),
                        )
                    })
                    .collect();
                self.sig_label_cache = Some((sig_gen, std::rc::Rc::new(map)));
            }
            // Rc clone so the table borrow does not overlap select_process.
            let list_sigs = self.sig_label_cache.as_ref().map(|(_, m)| std::rc::Rc::clone(m)).unwrap_or_default();
            // Leave room below the table for the details of the selected process.
            let reserve = if self.selected.is_some() { 330.0 } else { 8.0 };
            let table_height = (crate::inspect_page::visible_below(ui) - reserve).max(220.0);
            let head = |ui: &mut Ui, text: &str, active: bool, right: bool| {
                let t = RichText::new(text).size(11.5).family(theme::semibold_family()).color(if active { ACCENT() } else { MUTED() });
                let body = |ui: &mut Ui| {
                    ui.label(t);
                    if active {
                        ui.label(RichText::new(icon::CARET_DOWN).size(theme::CAPTION).color(ACCENT()));
                    }
                };
                if right {
                    ui.with_layout(Layout::right_to_left(Align::Center), body);
                } else {
                    body(ui);
                }
            };
            TableBuilder::new(ui)
                .striped(true)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .max_scroll_height(table_height)
                .column(Column::remainder().at_least(180.0))
                .column(Column::exact(84.0))
                .column(Column::exact(190.0))
                .column(Column::exact(210.0))
                // Disk I/O and Signature need a little extra width so the headers do not touch.
                .column(Column::exact(148.0))
                .column(Column::exact(168.0))
                .header(34.0, |mut h| {
                    h.col(|ui| head(ui, "Name", false, false));
                    h.col(|ui| head(ui, "PID", false, true));
                    h.col(|ui| head(ui, "CPU", sort == SortBy::Cpu, false));
                    h.col(|ui| head(ui, "Memory", sort == SortBy::Memory, false));
                    h.col(|ui| {
                        // A little space before Signature so the two headers do not touch.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(10.0);
                            head(ui, "Disk I/O", sort == SortBy::Disk, false);
                        });
                    });
                    h.col(|ui| head(ui, "Signature", false, false));
                })
                .body(|body| {
                    body.rows(32.0, rows.len(), |mut row| {
                        let r = &rows[row.index()];
                        row.set_selected(selected_pid == Some(r.pid));
                        let hot = top.contains(&r.pid);
                        row.col(|ui| {
                            ui.add_space(4.0);
                            ui.label(RichText::new(icon::APP_WINDOW).size(15.0).color(if hot { ACCENT() } else { MUTED() }));
                            let t = RichText::new(&r.name);
                            ui.label(if hot { t.family(theme::semibold_family()).color(theme::strong_text()) } else { t });
                        });
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(num(r.pid.to_string()).color(MUTED()));
                            });
                        });
                        row.col(|ui| {
                            ui.add_space(8.0);
                            usage_bar(ui, r.cpu / cpu_scale, &crate::procs::fmt_percent(r.cpu), level_color(r.cpu / 60.0), hot);
                        });
                        row.col(|ui| {
                            ui.add_space(8.0);
                            let share = r.mem_bytes as f32 / total_mem;
                            usage_bar(ui, r.mem_bytes as f32 / mem_scale, &fmt_bytes(r.mem_bytes), level_color(share * 5.0), hot);
                        });
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(num(fmt_bps(r.disk_bps)).color(MUTED()));
                                ui.add_space(8.0);
                            });
                        });
                        row.col(|ui| {
                            let (label, color, warn, tip) =
                                list_sigs.get(&r.pid).cloned().unwrap_or_else(|| ("checking...".to_owned(), MUTED(), false, String::new()));
                            let t = RichText::new(label).color(color);
                            ui.label(if warn { t.strong() } else { t }).on_hover_text(tip);
                        });
                        if row.response().clicked() {
                            clicked = Some(r.pid);
                        }
                    });
                });
            if let Some(pid) = clicked {
                self.select_process(pid);
            }
        }
        if let Some(sel) = self.selected.clone() {
            ui.add_space(8.0);
            self.detail_panel(ui, sel.pid, &sel.name, sel.created);
        }
    }

    pub(crate) fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some((pid, name, prot, created)) = self.confirm_kill.clone() else { return };
        let mut close = false;
        egui::Window::new(h2("End process?")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(
            ctx,
            |ui| {
                ui.label(format!("End {name} (PID {pid})? Unsaved data in it will be lost."));
                if prot == Protection::Warn {
                    ui.label(
                        RichText::new("Warning: ending Windows Explorer removes the taskbar and desktop until it is restarted.")
                            .color(AMBER()),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("End process").color(RED())).clicked() {
                        if procs::protection(pid, &name) == Protection::Critical {
                            self.status = format!("{name} is a protected system process - not ended");
                        } else {
                            self.status = format!("Ending {name}…");
                            let n = name.clone();
                            self.proc_ops.run(ctx, crate::manage::Reload::EndedProcess, move || {
                                procs::terminate(pid, &n, created)?;
                                Ok(format!("Ended {n} (PID {pid})"))
                            });
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            },
        );
        if close {
            self.confirm_kill = None;
        }
    }

    // ------------------------------------------------------------------ System Monitor

    pub(crate) fn system_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        page_title(ui, icon::CHART_LINE_UP, "System Monitor", "60-second history of CPU, memory, disks and network");
        self.system_overview(ui);
        self.system_top_and_alerts(ui);
    }

    fn system_overview(&mut self, ui: &mut Ui) {
        let s = &self.sampler;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "pair2", 0, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::CPU, ACCENT(), 28.0);
                            ui.label(h2("CPU"));
                            let (cpu_txt, cpu_col) = if s.cpu_ready {
                                (format!("{:.0}%", s.total_cpu), level_color(s.total_cpu / 100.0))
                            } else {
                                ("—".to_owned(), MUTED())
                            };
                            ui.label(RichText::new(cpu_txt).family(theme::semibold_family()).size(theme::SECTION).color(cpu_col));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(caption(format!("Up {}", fmt_uptime(s.uptime_secs))));
                            });
                        });
                        ui.label(caption(if s.cpu_brand_ready { s.cpu_brand.as_str() } else { "Measuring…" }));
                        chart(
                            ui,
                            "cpu_hist",
                            &s.history,
                            130.0,
                            100.0,
                            &[Series { color: ACCENT(), y: |p: &Sample| f64::from(p.cpu), legend: "CPU" }],
                            fmt_pct,
                        );
                        ui.add_space(4.0);
                        ui.label(caption("Per core heatmap"));
                        crate::viz_ui::core_heatmap(ui, "sys_cores", &s.per_core);
                    });
                } else if k == 1 {
                    card_eq(ui, "pair2", 1, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::MEMORY, VIOLET(), 28.0);
                            ui.label(h2("Memory"));
                            theme::value_label(ui, &fmt_bytes(s.mem_used), 16.0, true, TEXT());
                            ui.label(caption(format!("of {}", fmt_bytes(s.mem_total))));
                        });
                        ui.label(caption(if s.swap_total > 0 {
                            format!("Pagefile {} of {}", fmt_bytes(s.swap_used), fmt_bytes(s.swap_total))
                        } else {
                            "No pagefile".to_owned()
                        }));
                        let mem_max = s.mem_total.max(s.swap_total).max(1) as f64;
                        chart(
                            ui,
                            "mem_hist",
                            &s.history,
                            170.0,
                            mem_max,
                            &[
                                Series { color: GREEN(), y: |p: &Sample| p.mem as f64, legend: "Memory" },
                                Series { color: VIOLET(), y: |p: &Sample| p.swap as f64, legend: "Pagefile" },
                            ],
                            fmt_mem,
                        );
                        ui.add_space(4.0);
                        ui.label(caption("Breakdown"));
                        let total = s.mem_total.max(1) as f32;
                        let avail = s.mem_total.saturating_sub(s.mem_used);
                        hbar(ui, "In use", s.mem_used as f32 / total, &fmt_bytes(s.mem_used), level_color(s.mem_used as f32 / total));
                        hbar(ui, "Available", avail as f32 / total, &fmt_bytes(avail), GREEN());
                        if s.swap_total > 0 {
                            let f = s.swap_used as f32 / s.swap_total as f32;
                            hbar(ui, "Pagefile", f, &fmt_bytes(s.swap_used), VIOLET());
                        }
                    });
                }
            });
        });
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "pair3", 0, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::HARD_DRIVES, AMBER(), 28.0);
                            ui.label(h2("Disks"));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if s.disks_ready {
                                    ui.label(caption(format!("Read {}   Write {}", fmt_bps(s.disk_read_bps), fmt_bps(s.disk_write_bps))));
                                } else {
                                    ui.label(caption("Loading…"));
                                }
                            });
                        });
                        if !s.disks_ready {
                            ui.label(muted("Loading…"));
                        } else if s.disk_rows.is_empty() {
                            ui.label("No disks reported.");
                        }
                        for d in &s.disk_rows {
                            let frac = if d.total == 0 { 0.0 } else { d.used as f32 / d.total as f32 };
                            ui.horizontal(|ui| {
                                ui.label(semi(d.mount.trim_end_matches('\\')));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(caption(format!("{} free of {}", fmt_bytes(d.free), fmt_bytes(d.total))));
                                });
                            });
                            usage_bar(ui, frac, &format!("{:.0}% used", frac * 100.0), level_color(frac), false);
                            ui.add_space(4.0);
                        }
                    });
                } else if k == 1 {
                    card_eq(ui, "pair3", 1, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::WIFI_HIGH, TEAL(), 28.0);
                            ui.label(h2("Network"));
                            if s.net_ready {
                                ui.label(semi(format!("↓ {}   ↑ {}", fmt_bps(s.net_down_bps), fmt_bps(s.net_up_bps))));
                            } else {
                                ui.label(muted("Measuring…"));
                            }
                        });
                        let net_max = s.history.iter().map(|p| p.net_down.max(p.net_up)).fold(1024.0_f64, f64::max) * 1.2;
                        chart(
                            ui,
                            "net_hist",
                            &s.history,
                            110.0,
                            net_max,
                            &[
                                Series { color: TEAL(), y: |p: &Sample| p.net_down, legend: "Download" },
                                Series { color: AMBER(), y: |p: &Sample| p.net_up, legend: "Upload" },
                            ],
                            fmt_rate,
                        );
                        if !s.net_ready {
                            ui.label(muted("Measuring…"));
                        } else if s.nic_rows.is_empty() {
                            ui.label("No network interfaces reported.");
                        }
                        for n in &s.nic_rows {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&n.name).color(TEXT()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(num(format!("↓ {}   ↑ {}", fmt_bps(n.down_bps), fmt_bps(n.up_bps))).color(MUTED()));
                                });
                            });
                        }
                    });
                }
            });
        });
    }

    fn system_top_and_alerts(&mut self, ui: &mut Ui) {
        let mut jump = None;
        let mut lower: Option<(u32, String)> = None;
        let mut dismiss = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    card_eq(ui, "pair4", 0, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::LIGHTNING, ACCENT(), 28.0);
                            ui.label(h2("Top resource consumers"));
                        });
                        for (title, key) in [("By CPU", TopKey::Cpu), ("By memory", TopKey::Memory)] {
                            ui.label(caption(title));
                            for r in top_n(&self.sampler.rows, 5, key) {
                                ui.horizontal(|ui| {
                                    let stat = match key {
                                        TopKey::Cpu => crate::procs::fmt_percent(r.cpu),
                                        TopKey::Memory => fmt_bytes(r.mem_bytes),
                                    };
                                    ui.label(&r.name);
                                    ui.label(num(stat).color(MUTED()));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let can = procs::protection(r.pid, &r.name) != Protection::Critical;
                                        if ui.add_enabled(can, egui::Button::new("Lower priority").small()).clicked() {
                                            lower = Some((r.pid, r.name.clone()));
                                        }
                                        if ui.small_button("Show").clicked() {
                                            jump = Some(r.pid);
                                        }
                                    });
                                });
                            }
                        }
                    });
                } else if k == 1 {
                    card_eq(ui, "pair4", 1, |ui| {
                        ui.horizontal(|ui| {
                            icon_badge(ui, icon::BELL, AMBER(), 28.0);
                            ui.label(h2("Heavy-usage alerts"));
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(caption("CPU above"));
                            ui.add(egui::DragValue::new(&mut self.cpu_threshold).range(1.0..=100.0).suffix("%").speed(1.0));
                            ui.label(caption("or memory above"));
                            ui.add(egui::DragValue::new(&mut self.mem_threshold_gb).range(0.1..=256.0).suffix(" GB").speed(0.1));
                            ui.label(caption("for"));
                            ui.add(egui::DragValue::new(&mut self.hold_secs).range(2.0..=120.0).suffix(" s").speed(1.0));
                        });
                        if self.alerts.active.is_empty() {
                            ui.label(muted("No alerts. A process must stay above a threshold for the hold time."));
                        }
                        for a in &self.alerts.active {
                            egui::Frame::new()
                                .fill(theme::WARN_BG())
                                .stroke(Stroke::new(1.0_f32, AMBER().gamma_multiply(0.35)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(icon::WARNING).color(AMBER()));
                                        ui.label(semi(&a.name));
                                        pill(ui, None, &format!("{} {}", a.kind.label(), a.value), AMBER());
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(caption(&a.at));
                                        });
                                    });
                                    ui.horizontal(|ui| {
                                        let can = procs::protection(a.pid, &a.name) != Protection::Critical;
                                        if ui.add_enabled(can, egui::Button::new("Lower priority").small()).clicked() {
                                            lower = Some((a.pid, a.name.clone()));
                                        }
                                        if ui.small_button("Show in Processes").clicked() {
                                            jump = Some(a.pid);
                                        }
                                        if ui.small_button("Dismiss").clicked() {
                                            dismiss = Some(a.id);
                                        }
                                    });
                                });
                        }
                    });
                }
            });
        });
        if let Some((pid, name)) = lower {
            self.lower_priority(ui.ctx(), pid, &name);
        }
        if let Some(pid) = jump {
            self.jump_to_process(pid);
        }
        if let Some(id) = dismiss {
            self.alerts.dismiss(id);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn gauge_card(
    ui: &mut Ui,
    id: &str,
    ic: &str,
    label: &str,
    frac: f32,
    value: &str,
    sub: &str,
    spark: &[f32],
    spark_max: f32,
    color: Color32,
) {
    let _ = id;
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            icon_badge(ui, ic, color, 26.0);
            ui.vertical(|ui| {
                ui.label(caption(label));
                theme::value_label(ui, value, 32.0, true, TEXT()); // lint-fonts: allow dashboard gauge value
            });
        });
        meter_bar(ui, frac, color);
        ui.label(caption(sub));
        sparkline(ui, spark, spark_max, color, 36.0);
    });
}

/// A thin rounded progress bar.
fn meter_bar(ui: &mut Ui, frac: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    // v0.14.0: ease the fill towards the new value (repaints only while it moves).
    // Whole percents: small changes between readings do not start an animation, so an idle
    // Dashboard only redraws when a reading actually changes.
    let frac = (frac.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), TRACK());
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let fill = egui::Rect::from_min_size(rect.min, Vec2::new((rect.width() * f).max(6.0), rect.height()));
        p.rect_filled(fill, CornerRadius::same(3), color);
    }
}

fn brand(name: &str) -> (&'static str, Color32) {
    match name {
        "Google Chrome" => ("C", Color32::from_rgb(66, 133, 244)), // lint-colors: allow browser brand colour
        "Microsoft Edge" => ("E", Color32::from_rgb(0, 172, 193)), // lint-colors: allow browser brand colour
        "Mozilla Firefox" => ("F", Color32::from_rgb(255, 128, 0)), // lint-colors: allow browser brand colour
        _ => ("B", Color32::from_rgb(251, 84, 43)),                // lint-colors: allow browser brand colour
    }
}

fn browser_tile(ui: &mut Ui, name: &str, tex: Option<&egui::TextureHandle>, path: &str, with_url: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(236.0, 200.0), Sense::click());
    let hovered = resp.hovered();
    let (letter, color) = brand(name);
    let p = ui.painter();
    if hovered {
        p.add(
            egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: color.gamma_multiply(0.30) }
                .as_shape(rect, CornerRadius::same(16)),
        );
    }
    p.rect_filled(rect, CornerRadius::same(16), if hovered { CARD_HOVER() } else { CARD() });
    p.rect_stroke(
        rect,
        CornerRadius::same(16),
        Stroke::new(1.0_f32, if hovered { color.gamma_multiply(0.8) } else { BORDER() }),
        egui::StrokeKind::Inside,
    );
    let c = rect.center_top() + Vec2::new(0.0, 74.0);
    p.circle_filled(c, 48.0, color.gamma_multiply(0.14));
    match tex {
        Some(t) => {
            let img = egui::Rect::from_center_size(c, Vec2::splat(64.0));
            egui::Image::new(t).paint_at(ui, img);
        }
        None => {
            p.circle_filled(c, 40.0, color);
            p.text(c + Vec2::new(0.0, 1.0), Align2::CENTER_CENTER, letter, FontId::new(38.0, theme::semibold_family()), theme::ON_ACCENT());
        }
    }
    p.text(
        rect.center_top() + Vec2::new(0.0, 142.0),
        Align2::CENTER_CENTER,
        name,
        FontId::new(theme::SECTION, theme::semibold_family()),
        TEXT(),
    );
    p.text(
        rect.center_top() + Vec2::new(0.0, 168.0),
        Align2::CENTER_CENTER,
        if with_url { "Launch and open address" } else { "Click to launch" },
        FontId::proportional(theme::CAPTION),
        if hovered { color } else { MUTED() },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(path).clicked()
}
