//! Pages for the v0.14.0 features: Visualize (process bubble map and CPU core heatmap),
//! Memory (breakdown and treemap), Disk usage (folder sizes and treemap), Find file / window,
//! and Trust check (unsigned or invalid signatures, optional VirusTotal hash lookup).
//! VirusTotal settings and (from v0.16.0) confirmed Disk usage actions can change the PC.

#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::disk_actions::{self, ActionTarget};
use crate::diskuse::{self, Node, Progress, ScanResult};
use crate::filelock::{self, User};
use crate::icons as icon;
use crate::inspect::Sig;
use crate::manage::Job;
use crate::meminfo::{self, Breakdown};
use crate::procs::fmt_bytes;
use crate::theme::{self, caption, card, kv_grid, muted, num, page_title, pill, semi, ACCENT, AMBER, GREEN, MUTED, RED, TEAL, VIOLET};
use crate::trust::{self, Report as TrustReport, Source};
use crate::views::{self, SunNode, View}; // SunNode used by memory_sun
use crate::viz_ui::{self, Bubble, Tile, TileClick};
use crate::vt::{self, Report as VtReport};
use crate::winfind::{self, Picker, Step};
use crate::App;
use crate::Tab;

/// How many samples of per-process history are kept (2 s each, about 2 minutes).
const HIST: usize = 60;

pub struct SysxUi {
    pub mem: Job<Breakdown>,
    pub mem_path: Vec<usize>,
    /// Largest PID of each grouped tile in the "In use" treemap (click opens it).
    pub mem_groups_pid: Vec<u32>,
    pub disk_path_text: String,
    pub disk: Job<ScanResult>,
    pub disk_progress: Arc<Progress>,
    pub disk_nav: Vec<usize>,
    /// Path-bound selection for Open / Recycle (never a bare child index across navigation).
    pub disk_selected: Option<ActionTarget>,
    /// Confirmed Recycle Bin move waiting for Yes (exact path shown and re-checked at execution).
    pub disk_recycle: Option<ActionTarget>,
    /// Bumped when a scan starts and when a new scan result arrives; selections must match.
    pub disk_scan_gen: u64,
    pub disk_last_seen_gen: u64,
    pub disk_action_status: String,
    pub disk_ops: Job<String>,
    /// Folder chosen with the picker, delivered from the worker thread.
    pub pick_rx: Option<std::sync::mpsc::Receiver<Result<Option<String>, String>>>,
    pub pick_for_file: bool,
    pub file_text: String,
    pub file_job: Job<Vec<User>>,
    pub file_done_for: Option<String>,
    pub picker: Picker,
    pub picked: Option<(winfind::Hit, String)>,
    pub trust: Job<TrustReport>,
    pub vt_key_input: String,
    pub vt_msg: String,
    pub vt_jobs: HashMap<String, Job<VtReport>>,
    pub vt_hashes: HashMap<String, Job<String>>,
    /// Per-process history: pid -> (cpu %, memory bytes, disk bytes/s).
    pub hist_pid: Option<u32>,
    pub hist: VecDeque<(f32, f32, f32)>,
    pub bubbles_count: usize,
    pub vt_confirm_delete: bool,
    pub proc_mem: (Option<u32>, Option<()>),
    pub proc_mem_job: Job<Option<meminfo::ProcMemory>>,
    /// Chosen view per page (saved in views.txt in the settings folder).
    pub view_disk: View,
    pub view_mem: View,
    pub view_viz: View,
}

impl Default for SysxUi {
    fn default() -> Self {
        Self {
            mem: Job::new(),
            mem_path: Vec::new(),
            mem_groups_pid: Vec::new(),
            disk_path_text: String::new(),
            disk: Job::new(),
            disk_progress: Arc::new(Progress::default()),
            disk_nav: Vec::new(),
            disk_selected: None,
            disk_recycle: None,
            disk_scan_gen: 0,
            disk_last_seen_gen: 0,
            disk_action_status: String::new(),
            disk_ops: Job::new(),
            pick_rx: None,
            pick_for_file: false,
            file_text: String::new(),
            file_job: Job::new(),
            file_done_for: None,
            picker: Picker::default(),
            picked: None,
            trust: Job::new(),
            vt_key_input: String::new(),
            vt_msg: String::new(),
            vt_jobs: HashMap::new(),
            vt_hashes: HashMap::new(),
            hist_pid: None,
            hist: VecDeque::new(),
            bubbles_count: 40,
            vt_confirm_delete: false,
            proc_mem: (None, None),
            proc_mem_job: Job::new(),
            view_disk: views::load_view("disk", View::Treemap),
            view_mem: views::load_view("memory", View::Treemap),
            view_viz: views::load_view("visualize", View::Bubbles),
        }
    }
}

fn demo() -> bool {
    cfg!(not(windows)) && std::env::var_os("TOOLBOX_DEMO").is_some()
}

impl App {
    /// Called for every new sample: keeps the history of the selected process.
    pub(crate) fn sysx_sample(&mut self) {
        let Some(sel) = self.selected.as_ref().map(|s| s.pid) else {
            self.sysx.hist_pid = None;
            self.sysx.hist.clear();
            return;
        };
        if self.sysx.hist_pid != Some(sel) {
            self.sysx.hist_pid = Some(sel);
            self.sysx.hist.clear();
        }
        if let Some(r) = self.sampler.rows.iter().find(|r| r.pid == sel) {
            self.sysx.hist.push_back((r.cpu, r.mem_bytes as f32, r.disk_bps as f32));
            while self.sysx.hist.len() > HIST {
                self.sysx.hist.pop_front();
            }
        }
    }

    // ------------------------------------------------------------------ Visualize

    pub(crate) fn visualize_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        page_title(
            ui,
            icon::CHART_BAR,
            "Visualize",
            "Processes by memory, as a bubble map, treemap, sunburst, bar list or table, and a heatmap of every CPU core",
        );
        let mut open = None;
        let mut view = self.sysx.view_viz;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(semi("Processes by memory"));
                ui.add_space(8.0);
                if views::switcher(ui, "viz_view", &mut view, &[View::Bubbles, View::Treemap, View::Sunburst, View::Bars, View::Table]) {
                    self.sysx.view_viz = view;
                    views::save_view("visualize", view);
                }
            });
            if view != View::Bubbles {
                let mut rows: Vec<_> = self.sampler.rows.iter().filter(|r| r.pid != 0).collect();
                rows.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes));
                let top = self.sysx.bubbles_count;
                let tiles: Vec<Tile> = rows
                    .iter()
                    .take(top)
                    .enumerate()
                    .map(|(i, r)| Tile {
                        label: format!("{} ({})", r.name, r.pid),
                        value: r.mem_bytes as f64,
                        value_text: format!("{}  ·  CPU {}", fmt_bytes(r.mem_bytes), crate::procs::fmt_percent(r.cpu)),
                        index: i,
                        can_open: false,
                        color: theme::tile_palette(i),
                    })
                    .collect();
                let pids: Vec<u32> = rows.iter().take(top).map(|r| r.pid).collect();
                let click = match view {
                    View::Treemap => viz_ui::treemap(ui, "viz_treemap", &tiles, 420.0),
                    View::Sunburst => {
                        let root = SunNode {
                            label: format!("Top {} processes", tiles.len()),
                            value: tiles.iter().map(|t| t.value).sum(),
                            value_text: fmt_bytes(tiles.iter().map(|t| t.value as u64).sum()),
                            top: 0,
                            can_open: false,
                            selectable: true,
                            color: ACCENT(),
                            children: tiles
                                .iter()
                                .map(|t| SunNode {
                                    label: t.label.clone(),
                                    value: t.value,
                                    value_text: t.value_text.clone(),
                                    top: t.index,
                                    can_open: false,
                                    selectable: true,
                                    color: t.color,
                                    children: Vec::new(),
                                })
                                .collect(),
                        };
                        views::sunburst(ui, "viz_sun", &root, views::fit_height(ui, 36.0, 440.0))
                    }
                    View::Bars => views::bar_list(ui, "viz_bars", &tiles),
                    _ => views::table(ui, "viz_table", &tiles, "Memory"),
                };
                match click {
                    TileClick::Select(i) | TileClick::Open(i) => {
                        if let Some(&pid) = pids.get(i) {
                            open = Some(pid);
                        }
                    }
                    TileClick::None => {}
                }
                ui.label(caption("Hover an item for details; click it to open the process on the Processes page."));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(semi("Process bubble map"));
                ui.add_space(8.0);
                ui.label(muted("Show"));
                for n in [20usize, 40, 80] {
                    ui.selectable_value(&mut self.sysx.bubbles_count, n, format!("Top {n}"));
                }
                ui.add_space(12.0);
                viz_ui::bubble_legend(ui);
            });
            let mut rows: Vec<_> = self.sampler.rows.iter().collect();
            rows.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes));
            let bubbles: Vec<Bubble> = rows
                .iter()
                .take(self.sysx.bubbles_count)
                .filter(|r| r.pid != 0)
                .map(|r| Bubble { pid: r.pid, name: r.name.clone(), mem: r.mem_bytes, cpu: r.cpu })
                .collect();
            let selected = self.selected.as_ref().map(|s| s.pid);
            let h = views::fit_height(ui, 30.0, 720.0).max(160.0);
            if let Some(pid) = viz_ui::bubble_map(ui, "proc_bubbles", &bubbles, h, selected) {
                open = Some(pid);
            }
            ui.label(caption("Hover a bubble for details; click it to open the process on the Processes page."));
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(semi("CPU core heatmap"));
                ui.label(caption(if self.sampler.cpu_ready {
                    format!("{} logical cores  ·  total {:.0}%", self.sampler.per_core.len(), self.sampler.total_cpu)
                } else {
                    format!("{} logical cores  ·  total —", self.sampler.per_core.len().max(1))
                }));
            });
            viz_ui::core_heatmap(ui, "viz_cores", &self.sampler.per_core);
        });
        if let Some(pid) = open {
            self.select_process(pid);
            self.tab = Tab::Processes;
        }
    }

    // ------------------------------------------------------------------ Memory

    pub(crate) fn memory_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        let mut refresh = false;
        crate::theme::page_header(ui, icon::MEMORY, "Memory", "Where the physical memory and commit charge go (read-only)", |ui| {
            refresh = ui.button(format!("{}  Refresh", icon::ARROWS_CLOCKWISE)).clicked();
        });
        self.sysx.mem.poll();
        if refresh && !self.sysx.mem.loading() {
            self.sysx.mem.data = None;
        }
        self.sysx.mem.ensure(ui.ctx(), meminfo::breakdown);
        let Some(res) = self.sysx.mem.data.clone() else {
            crate::theme::loading(ui, "Reading memory information…");
            return;
        };
        let b = match res {
            Ok(b) => b,
            Err(e) => {
                ui.label(RichText::new(e).color(RED()));
                return;
            }
        };
        let s = &b.system;
        let free = s.physical_available.saturating_sub(s.cached);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                let pct = if s.commit_limit > 0 { s.commit_total as f64 * 100.0 / s.commit_limit as f64 } else { 0.0 };
                if k == 0 {
                    crate::theme::stat_tile(
                        ui,
                        icon::MEMORY,
                        VIOLET(),
                        "Physical memory",
                        &fmt_bytes(s.physical_total),
                        &format!("{} in use", fmt_bytes(s.in_use())),
                    );
                } else if k == 1 {
                    crate::theme::stat_tile(
                        ui,
                        icon::STACK,
                        TEAL(),
                        "Available",
                        &fmt_bytes(s.physical_available),
                        &format!("{} cached, {} free", fmt_bytes(s.cached), fmt_bytes(free)),
                    );
                } else if k == 2 {
                    crate::theme::stat_tile(
                        ui,
                        icon::HARD_DRIVE,
                        ACCENT(),
                        "Commit charge",
                        &fmt_bytes(s.commit_total),
                        &format!("of {} limit ({pct:.0}%)", fmt_bytes(s.commit_limit)),
                    );
                } else if k == 3 {
                    crate::theme::stat_tile(
                        ui,
                        icon::CPU,
                        AMBER(),
                        "Kernel",
                        &fmt_bytes(s.kernel_paged + s.kernel_nonpaged),
                        &format!("paged {}, nonpaged {}", fmt_bytes(s.kernel_paged), fmt_bytes(s.kernel_nonpaged)),
                    );
                }
            });
        });
        card(ui, |ui| {
            // Breadcrumb
            ui.horizontal_wrapped(|ui| {
                ui.label(semi("Memory treemap"));
                ui.add_space(8.0);
                if !self.sysx.mem_path.is_empty() && ui.button(format!("{}  Back", icon::ARROW_LEFT)).clicked() {
                    self.sysx.mem_path.pop();
                    viz_ui::restart_zoom(ui, "mem_treemap");
                }
                let crumb = match self.sysx.mem_path.as_slice() {
                    [] => "Physical memory".to_owned(),
                    [1, ..] => "Physical memory  ›  In use".to_owned(),
                    [0, ..] => "Physical memory  ›  Available".to_owned(),
                    _ => String::new(),
                };
                ui.label(muted(crumb));
            });
            let mb = |v: u64| fmt_bytes(v);
            let mut tiles: Vec<Tile> = Vec::new();
            self.sysx.mem_groups_pid.clear();
            match self.sysx.mem_path.first().copied() {
                None => {
                    tiles.push(Tile {
                        label: "In use".into(),
                        value: s.in_use() as f64,
                        value_text: mb(s.in_use()),
                        index: 1,
                        can_open: true,
                        color: VIOLET(),
                    });
                    tiles.push(Tile {
                        label: "Available".into(),
                        value: s.physical_available as f64,
                        value_text: mb(s.physical_available),
                        index: 0,
                        can_open: true,
                        color: TEAL(),
                    });
                }
                Some(0) => {
                    tiles.push(Tile {
                        label: "Cached (standby)".into(),
                        value: s.cached.min(s.physical_available) as f64,
                        value_text: mb(s.cached),
                        index: 0,
                        can_open: false,
                        color: TEAL(),
                    });
                    tiles.push(Tile {
                        label: "Free".into(),
                        value: free as f64,
                        value_text: mb(free),
                        index: 1,
                        can_open: false,
                        color: GREEN(),
                    });
                }
                Some(_) => {
                    // Group every copy of a program (chrome.exe, msedge.exe, ...) into one tile.
                    let sum_ws: u64 = b.procs.iter().map(|p| p.working_set).sum();
                    let mut groups: Vec<(String, u64, usize, u32, u64)> = Vec::new(); // name, total, count, biggest pid, biggest ws
                    for p in &b.procs {
                        let key = p.name.to_lowercase();
                        if let Some(g) = groups.iter_mut().find(|g| g.0.to_lowercase() == key) {
                            g.1 += p.working_set;
                            g.2 += 1;
                            if p.working_set > g.4 {
                                g.3 = p.pid;
                                g.4 = p.working_set;
                            }
                        } else {
                            groups.push((p.name.clone(), p.working_set, 1, p.pid, p.working_set));
                        }
                    }
                    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    let groups_top = 24usize;
                    for (i, g) in groups.iter().take(groups_top).enumerate() {
                        let label = if g.2 > 1 { format!("{} ({} copies)", g.0, g.2) } else { g.0.clone() };
                        tiles.push(Tile {
                            label,
                            value: g.1 as f64,
                            value_text: format!("{} in RAM", mb(g.1)),
                            index: i,
                            can_open: false,
                            color: theme::tile_palette(i),
                        });
                        self.sysx.mem_groups_pid.push(g.3);
                    }
                    let shown: usize = groups.iter().take(groups_top).map(|g| g.2).sum();
                    let rest: u64 = groups.iter().skip(groups_top).map(|g| g.1).sum();
                    let other_sys = s.in_use().saturating_sub(sum_ws);
                    if rest > 0 {
                        tiles.push(Tile {
                            label: format!("Other programs ({})", groups.len().saturating_sub(groups_top)),
                            value: rest as f64,
                            value_text: format!("{} in RAM, {} processes", mb(rest), b.procs.len().saturating_sub(shown)),
                            index: 10_000,
                            can_open: false,
                            color: MUTED(),
                        });
                    }
                    if other_sys > 0 {
                        tiles.push(Tile {
                            label: "Kernel, drivers and shared".into(),
                            value: other_sys as f64,
                            value_text: mb(other_sys),
                            index: 10_001,
                            can_open: false,
                            color: AMBER(),
                        });
                    }
                }
            }
            let mut open_proc = None;
            let mut view = self.sysx.view_mem;
            ui.horizontal_wrapped(|ui| {
                if views::switcher(ui, "mem_view", &mut view, &[View::Treemap, View::Sunburst, View::Bars, View::Table]) {
                    self.sysx.view_mem = view;
                    views::save_view("memory", view);
                }
            });
            let click = match view {
                View::Sunburst => {
                    let root = memory_sun(s, free, &b, self.sysx.mem_path.first().copied(), &tiles);
                    views::sunburst(ui, "mem_sun", &root, views::fit_height(ui, 36.0, 420.0))
                }
                View::Bars => views::bar_list(ui, "mem_bars", &tiles),
                View::Table => views::table(ui, "mem_table", &tiles, "Memory"),
                _ => viz_ui::treemap(ui, "mem_treemap", &tiles, 380.0),
            };
            match click {
                TileClick::Open(i) if self.sysx.mem_path.is_empty() => self.sysx.mem_path.push(i),
                TileClick::Select(i) if self.sysx.mem_path.first() == Some(&1) => {
                    open_proc = self.sysx.mem_groups_pid.get(i).copied();
                }
                _ => {}
            }
            ui.label(caption("Click a section to look inside it; Back goes up one level. Working sets share memory between processes, so they are an approximation."));
            if let Some(pid) = open_proc {
                if self.sampler.exists(pid) {
                    self.select_process(pid);
                    self.tab = Tab::Processes;
                }
            }
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(semi("Memory by process"));
                ui.label(caption(format!("{} processes read", b.procs.len())));
                if b.not_readable > 0 {
                    pill(ui, None, &format!("{} not readable without admin", b.not_readable), AMBER());
                }
            });
            TableBuilder::new(ui)
                .striped(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .max_scroll_height(420.0)
                .column(Column::remainder().at_least(180.0))
                .column(Column::exact(70.0))
                .column(Column::exact(130.0))
                .column(Column::exact(130.0))
                .column(Column::exact(140.0))
                .header(30.0, |mut h| {
                    for t in ["Process", "PID", "Working set", "Private bytes", "Peak working set"] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).size(11.5).color(MUTED()));
                        });
                    }
                })
                .body(|body| {
                    let n = b.procs.len().min(300);
                    body.rows(28.0, n, |mut row| {
                        let p = &b.procs[row.index()];
                        row.col(|ui| {
                            ui.label(&p.name);
                        });
                        row.col(|ui| {
                            crate::theme::num_cell(ui, p.pid.to_string(), MUTED());
                        });
                        for v in [p.working_set, p.private_bytes, p.peak_working_set] {
                            row.col(|ui| {
                                crate::theme::num_cell(ui, fmt_bytes(v), crate::theme::TEXT());
                            });
                        }
                    });
                });
            ui.add_space(6.0);
            kv_grid(
                ui,
                "mem_extra",
                &[
                    ("Commit peak".to_owned(), fmt_bytes(s.commit_peak)),
                    ("Handles".to_owned(), s.handles.to_string()),
                    ("Processes / threads".to_owned(), format!("{} / {}", s.processes, s.threads)),
                ],
            );
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Folder and file pickers
// ---------------------------------------------------------------------------------------------

impl SysxUi {
    fn start_pick(&mut self, ctx: &egui::Context, for_file: bool) {
        if self.pick_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = if for_file { pick_file() } else { crate::pick::pick_folder("Choose a folder to measure") };
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.pick_rx = Some(rx);
        self.pick_for_file = for_file;
    }
}

#[cfg(windows)]
fn pick_file() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new().set_title("Choose a file").pick_file().map(|p| p.to_string_lossy().into_owned()))
}

#[cfg(not(windows))]
fn pick_file() -> Result<Option<String>, String> {
    Err("The file picker is part of the Windows build. Type a path instead.".to_owned())
}

fn node_at<'a>(root: &'a Node, nav: &[usize]) -> &'a Node {
    let mut n = root;
    for &i in nav {
        match n.children.get(i) {
            Some(c) => n = c,
            None => break,
        }
    }
    n
}

impl App {
    /// Takes a finished folder or file choice from the picker thread.
    fn poll_pick(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.sysx.pick_rx else { return };
        match rx.try_recv() {
            Ok(r) => {
                let for_file = self.sysx.pick_for_file;
                self.sysx.pick_rx = None;
                match r {
                    Ok(Some(p)) => {
                        if for_file {
                            self.sysx.file_text = p;
                        } else {
                            // Only fill in the folder; the scan starts when the user presses Scan.
                            self.sysx.disk_path_text = p;
                            let _ = ctx;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => self.status = e,
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.sysx.pick_rx = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn start_disk_scan(&mut self, ctx: &egui::Context) {
        if self.sysx.disk.loading() {
            return;
        }
        self.sysx.disk_nav.clear();
        self.sysx.disk_scan_gen = self.sysx.disk_scan_gen.wrapping_add(1);
        self.sysx.disk_selected = disk_actions::clear_selection_on_navigate();
        self.sysx.disk_recycle = None;
        let text = self.sysx.disk_path_text.clone();
        // Keep showing the last result while the new scan runs; selection stays cleared.
        if demo() {
            let root = if text.trim().is_empty() { "C:\\Users\\demo".to_owned() } else { text };
            self.sysx.disk.start(ctx, move || Ok(diskuse::demo(&root)));
            return;
        }
        match diskuse::check_folder(&text) {
            Ok(path) => {
                self.sysx.disk_progress = Arc::new(Progress::default());
                let prog = Arc::clone(&self.sysx.disk_progress);
                self.sysx.disk.start(ctx, move || diskuse::scan(&path, &prog));
            }
            Err(e) => self.sysx.disk.data = Some(Err(e)),
        }
    }

    /// Stops a running Disk usage scan (called when the user leaves that page).
    pub(crate) fn cancel_disk_scan(&self) {
        if self.sysx.disk.loading() {
            self.sysx.disk_progress.cancel.store(true, Ordering::Relaxed);
        }
    }

    // ------------------------------------------------------------------ Disk usage

    pub(crate) fn disk_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        page_title(
            ui,
            icon::HARD_DRIVES,
            "Disk usage",
            "Which folders use the space; open a folder in Explorer or move one to the Recycle Bin (preview)",
        );
        self.poll_pick(ui.ctx());
        let gen_before = self.sysx.disk.generation();
        self.sysx.disk.poll();
        if self.sysx.disk.generation() != gen_before {
            // New scan result arrived: bump identity and drop selections bound to the old tree.
            self.sysx.disk_scan_gen = self.sysx.disk_scan_gen.wrapping_add(1);
            self.sysx.disk_selected = None;
            self.sysx.disk_recycle = None;
        }
        self.sysx.disk_last_seen_gen = self.sysx.disk.generation();
        let before_gen = self.sysx.disk_ops.loaded_at.clone();
        self.sysx.disk_ops.poll();
        if self.sysx.disk_ops.loaded_at != before_gen {
            match self.sysx.disk_ops.data.as_ref() {
                Some(Ok(msg)) => {
                    self.sysx.disk_action_status = msg.clone();
                    if msg.contains("Moved ") && msg.contains("Recycle Bin") {
                        self.start_disk_scan(ui.ctx());
                    }
                }
                Some(Err(e)) => self.sysx.disk_action_status = e.clone(),
                None => {}
            }
        }
        if self.sysx.disk_path_text.is_empty() {
            if let Some(d) = diskuse::drives().into_iter().next() {
                self.sysx.disk_path_text = d;
            }
        }
        let scanning = self.sysx.disk.loading();
        let mut start = false;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Folder"));
                let r = ui.add(egui::TextEdit::singleline(&mut self.sysx.disk_path_text).hint_text("e.g. C:\\Users").desired_width(360.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    start = true;
                }
                if ui.button(format!("{}  Browse…", icon::FOLDER_OPEN)).clicked() {
                    self.sysx.start_pick(ui.ctx(), false);
                }
                if scanning {
                    if ui.button("Stop scan").clicked() {
                        self.sysx.disk_progress.cancel.store(true, Ordering::Relaxed);
                    }
                } else if crate::theme::primary_button(ui, true, "Scan").clicked() {
                    start = true;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(caption("Drives"));
                for d in diskuse::drives() {
                    if ui.small_button(&d).clicked() {
                        self.sysx.disk_path_text = d;
                    }
                }
                if let Ok(home) = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
                    if ui.small_button("My user folder").clicked() {
                        self.sysx.disk_path_text = home;
                        start = true;
                    }
                }
            });
            if scanning {
                let n = self.sysx.disk_progress.entries.load(Ordering::Relaxed);
                let b = self.sysx.disk_progress.bytes.load(Ordering::Relaxed);
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(muted(format!(
                        "Scanning in the background (low priority)… {} items, {}",
                        crate::procs::group_thousands(n),
                        fmt_bytes(b)
                    )));
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        });
        if start {
            self.start_disk_scan(ui.ctx());
        }
        let disk_err = self.sysx.disk.err().map(str::to_owned);
        let disk_rc = self.sysx.disk.ok_rc();
        if disk_rc.is_none() && disk_err.is_none() {
            if !scanning && !self.sysx.disk.loading() {
                card(ui, |ui| {
                    ui.label(muted(
                        "Choose a folder or drive and press Scan. The scan runs in the background at low priority and stops if you leave this page. Links and junctions are not followed, and nothing is changed.",
                    ));
                });
            }
            return;
        };
        if let Some(e) = disk_err {
            ui.label(RichText::new(e).color(RED()));
            return;
        }
        let result = disk_rc.clone().unwrap_or_default();
        let cur = node_at(&result.root, &self.sysx.disk_nav);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if !self.sysx.disk_nav.is_empty() && ui.button("‹  Back").clicked() {
                    self.sysx.disk_nav.pop();
                    self.sysx.disk_selected = disk_actions::clear_selection_on_navigate();
                    self.sysx.disk_recycle = None;
                    viz_ui::restart_zoom(ui, "disk_treemap");
                }
                if !self.sysx.disk_nav.is_empty() && ui.button("Top").clicked() {
                    self.sysx.disk_nav.clear();
                    self.sysx.disk_selected = disk_actions::clear_selection_on_navigate();
                    self.sysx.disk_recycle = None;
                    viz_ui::restart_zoom(ui, "disk_treemap");
                }
                let mut crumb = result.root.name.clone();
                let mut n = &result.root;
                for &i in &self.sysx.disk_nav {
                    if let Some(c) = n.children.get(i) {
                        crumb.push_str("  ›  ");
                        crumb.push_str(&c.name);
                        n = c;
                    }
                }
                ui.label(semi(crumb));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption(format!("{}  ·  {} files  ·  {} folders", fmt_bytes(cur.bytes), cur.files, cur.folders)));
                });
            });
            let mut view = self.sysx.view_disk;
            ui.horizontal_wrapped(|ui| {
                if views::switcher(ui, "disk_view", &mut view, &[View::Treemap, View::Sunburst, View::Bars, View::Table]) {
                    self.sysx.view_disk = view;
                    views::save_view("disk", view);
                }
            });
            let tiles: Vec<Tile> = cur
                .children
                .iter()
                .enumerate()
                .filter(|(_, c)| c.bytes > 0)
                .map(|(i, c)| Tile {
                    label: c.name.clone(),
                    value: c.bytes as f64,
                    value_text: format!(
                        "{}  ·  {}",
                        fmt_bytes(c.bytes),
                        crate::procs::fmt_percent(if cur.bytes > 0 { (c.bytes as f64 * 100.0 / cur.bytes as f64) as f32 } else { 0.0 })
                    ),
                    index: i,
                    can_open: c.is_dir && !c.children.is_empty(),
                    color: if c.is_dir { theme::tile_palette(i) } else { MUTED() },
                })
                .collect();
            let click = match view {
                View::Sunburst => views::sunburst(ui, "disk_sun", &disk_actions::disk_sun_nodes(cur), views::fit_height(ui, 30.0, 440.0)),
                View::Bars => views::bar_list(ui, "disk_bars", &tiles),
                View::Table => views::table(ui, "disk_table", &tiles, "Size"),
                _ => viz_ui::treemap(ui, "disk_treemap", &tiles, 400.0),
            };
            match click {
                TileClick::Open(i) => {
                    // Drill-in clears selection so a stale child index cannot retarget.
                    self.sysx.disk_nav.push(i);
                    self.sysx.disk_selected = disk_actions::clear_selection_on_navigate();
                    self.sysx.disk_recycle = None;
                    self.sysx.disk_action_status.clear();
                }
                TileClick::Select(i) => match disk_actions::select_child_gen(cur, i, self.sysx.disk_scan_gen) {
                    Ok(t) => {
                        self.sysx.disk_selected = Some(t);
                        self.sysx.disk_action_status.clear();
                    }
                    Err(r) => {
                        self.sysx.disk_selected = None;
                        self.sysx.disk_action_status = r.message();
                    }
                },
                TileClick::None => {}
            }
            ui.label(caption("Click a folder to open it; Back goes up one level. Grey items are files. Summary rows cannot be recycled."));
            self.disk_action_bar(ui, cur);
        });
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(semi("Largest items here"));
                ui.label(caption(format!("scan took {:.1} s", result.seconds)));
                if result.not_readable > 0 {
                    pill(ui, None, &format!("{} folders not readable", result.not_readable), AMBER());
                }
                if result.skipped > 0 {
                    pill(ui, None, &format!("{} links skipped", result.skipped), MUTED());
                }
                if result.truncated {
                    pill(ui, Some(icon::WARNING), "scan stopped at the item limit", AMBER());
                }
                if result.cancelled {
                    pill(ui, None, "scan stopped by you (partial)", AMBER());
                }
                if self.sysx.disk_nav.is_empty() {
                    if let Some((total, free)) = diskuse::drive_space(std::path::Path::new(&result.root.path)) {
                        ui.label(caption(format!("drive: {} free of {}", fmt_bytes(free), fmt_bytes(total))));
                    }
                }
            });
            let mut open = None;
            TableBuilder::new(ui)
                .striped(true)
                .sense(egui::Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::remainder().at_least(200.0))
                .column(Column::exact(70.0))
                .column(Column::exact(110.0))
                .column(Column::exact(80.0))
                .column(Column::exact(90.0))
                .column(Column::exact(200.0))
                .header(30.0, |mut h| {
                    for t in ["Name", "Type", "Size", "Share", "Files", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).size(11.5).color(MUTED()));
                        });
                    }
                })
                .body(|body| {
                    body.rows(28.0, cur.children.len(), |mut row| {
                        let i = row.index();
                        let c = &cur.children[i];
                        row.col(|ui| {
                            ui.label(RichText::new(if c.is_dir { icon::FOLDER } else { icon::FILE }).color(if c.is_dir {
                                ACCENT()
                            } else {
                                MUTED()
                            }));
                            ui.label(&c.name);
                        });
                        row.col(|ui| {
                            ui.label(caption(if c.is_dir { "Folder" } else { "File" }));
                        });
                        row.col(|ui| {
                            crate::theme::num_cell(ui, fmt_bytes(c.bytes), crate::theme::TEXT());
                        });
                        let share = if cur.bytes > 0 { c.bytes as f32 / cur.bytes as f32 } else { 0.0 };
                        row.col(|ui| {
                            crate::theme::num_cell(ui, crate::procs::fmt_percent(share * 100.0), crate::theme::TEXT());
                        });
                        row.col(|ui| {
                            crate::theme::num_cell(ui, if c.is_dir { c.files.to_string() } else { String::new() }, MUTED());
                        });
                        row.col(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(egui::vec2((ui.available_width() - 8.0).max(10.0), 8.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, egui::CornerRadius::same(4), crate::theme::TRACK());
                            let mut f = r;
                            f.set_width((r.width() * share).max(2.0));
                            ui.painter().rect_filled(f, egui::CornerRadius::same(4), ACCENT());
                        });
                        if row.response().clicked() {
                            if c.is_dir && !c.children.is_empty() {
                                open = Some(i);
                            } else {
                                match disk_actions::select_child_gen(cur, i, self.sysx.disk_scan_gen) {
                                    Ok(t) => {
                                        self.sysx.disk_selected = Some(t);
                                        self.sysx.disk_action_status.clear();
                                    }
                                    Err(r) => {
                                        self.sysx.disk_selected = None;
                                        self.sysx.disk_action_status = r.message();
                                    }
                                }
                            }
                        }
                    });
                });
            if let Some(i) = open {
                self.sysx.disk_nav.push(i);
                self.sysx.disk_selected = disk_actions::clear_selection_on_navigate();
                self.sysx.disk_recycle = None;
                self.sysx.disk_action_status.clear();
                viz_ui::restart_zoom(ui, "disk_treemap");
            }
        });
        self.disk_recycle_modal(ui);
    }

    fn disk_action_bar(&mut self, ui: &mut Ui, cur: &Node) {
        if self.sysx.disk.loading() {
            ui.label(caption("Scan in progress — Open and Recycle wait until it finishes."));
            self.sysx.disk_selected = None;
            self.sysx.disk_recycle = None;
            return;
        }
        if let Some(sel) = self.sysx.disk_selected.as_ref() {
            if !disk_actions::selection_valid_for_scan(sel, self.sysx.disk_scan_gen) {
                self.sysx.disk_selected = None;
                self.sysx.disk_recycle = None;
            }
        }
        ui.horizontal_wrapped(|ui| {
            let this_label = format!("{}  This folder", icon::FOLDER);
            let this_resp = ui.button(&this_label);
            this_resp.clone().widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Act on this folder"));
            if this_resp.on_hover_text("Select the folder shown in the breadcrumb for Open / Recycle.").clicked() {
                match disk_actions::target_for_gen(cur, self.sysx.disk_scan_gen) {
                    Ok(t) => {
                        self.sysx.disk_selected = Some(t);
                        self.sysx.disk_action_status.clear();
                    }
                    Err(r) => {
                        self.sysx.disk_selected = None;
                        self.sysx.disk_action_status = r.message();
                    }
                }
            }
            if ui.small_button("Clear selection").clicked() {
                self.sysx.disk_selected = None;
                self.sysx.disk_recycle = None;
            }
        });
        let Some(target) = self.sysx.disk_selected.clone() else {
            ui.label(caption("Select a child in the chart or list, or press This folder to act on the current path."));
            if !self.sysx.disk_action_status.is_empty() {
                ui.label(caption(&self.sysx.disk_action_status));
            }
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(semi(format!("Selected: {} — {}", target.display_name, target.path.display())));
            let open_label = format!("{}  Open in Explorer", icon::FOLDER_OPEN);
            let open_resp = ui.button(&open_label);
            open_resp.clone().widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &open_label));
            if open_resp.clicked() {
                let t = target.clone();
                self.sysx.disk_ops.data = None;
                self.sysx.disk_ops.start(ui.ctx(), move || disk_actions::open_in_explorer(&t));
            }
            if disk_actions::recycle_preview_enabled() {
                let recycle_label = format!("{}  {}", icon::TRASH, disk_actions::RECYCLE_PREVIEW_LABEL);
                let recycle_resp = crate::theme::danger_button(ui, !self.sysx.disk_ops.loading(), &recycle_label);
                recycle_resp.clone().widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &recycle_label));
                if recycle_resp.clicked() {
                    match disk_actions::recycle_plan(&target) {
                        Ok(()) => self.sysx.disk_recycle = Some(target),
                        Err(r) => self.sysx.disk_action_status = r.message(),
                    }
                }
            } else {
                ui.label(caption("Recycle Bin preview is off (Settings)."));
            }
        });
        if !self.sysx.disk_action_status.is_empty() {
            ui.label(caption(&self.sysx.disk_action_status));
        }
    }

    fn disk_recycle_modal(&mut self, ui: &mut Ui) {
        if !disk_actions::recycle_preview_enabled() {
            self.sysx.disk_recycle = None;
            return;
        }
        let Some(target) = self.sysx.disk_recycle.clone() else { return };
        let mut close = false;
        let mut go = false;
        let modal = egui::Modal::new(egui::Id::unique(egui::IdSalt::new("disk_recycle_modal"))).show(ui.ctx(), |ui| {
            ui.set_min_width(420.0);
            ui.set_max_width(560.0);
            ui.heading("Move to Recycle Bin?");
            for line in disk_actions::confirmation_lines(&target, "Move to Recycle Bin") {
                ui.add(egui::Label::new(caption(line)).wrap());
            }
            ui.add(
                egui::Label::new(muted(
                    "Preview: refused when Windows cannot place the item in the Recycle Bin. Success needs per-item confirmation.",
                ))
                .wrap(),
            );
            ui.horizontal(|ui| {
                // Cancel first so it is the natural initial focus.
                if ui.button("Cancel").clicked() {
                    close = true;
                }
                if crate::theme::danger_button(ui, true, "Move to Recycle Bin").clicked() {
                    go = true;
                    close = true;
                }
            });
        });
        if modal.should_close() {
            close = true;
        }
        if go {
            let t = target;
            self.sysx.disk_ops.start(ui.ctx(), move || disk_actions::move_to_recycle_bin(&t));
        }
        if close {
            self.sysx.disk_recycle = None;
        }
    }
}

impl App {
    // ------------------------------------------------------------------ Find file / window

    fn poll_picker(&mut self, ctx: &egui::Context) {
        if !self.sysx.picker.active {
            return;
        }
        #[cfg(windows)]
        let inp = winfind::input();
        #[cfg(not(windows))]
        let inp = {
            // Demo: pretend the user clicks another window shortly after starting.
            let t = ctx.data(|d| d.get_temp::<f64>(egui::Id::unique("demo_pick_started")));
            let now = ctx.input(|i| i.time);
            match t {
                None => {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("demo_pick_started"), now));
                    winfind::Input::default()
                }
                Some(s) if now - s > 0.6 => winfind::Input { left_down: true, escape_down: false },
                Some(_) => winfind::Input::default(),
            }
        };
        match self.sysx.picker.step(inp, winfind::window_under_cursor) {
            Step::Waiting => ctx.request_repaint_after(std::time::Duration::from_millis(40)),
            Step::Cancelled => {
                self.status = "Window picker cancelled".to_owned();
                ctx.data_mut(|d| d.remove::<f64>(egui::Id::unique("demo_pick_started")));
            }
            Step::Picked(h) => {
                ctx.data_mut(|d| d.remove::<f64>(egui::Id::unique("demo_pick_started")));
                let name = self.sampler.rows.iter().find(|r| r.pid == h.pid).map_or_else(|| "process".to_owned(), |r| r.name.clone());
                self.sysx.picked = Some((h, name));
            }
        }
    }

    pub(crate) fn find_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        page_title(ui, icon::MAGNIFYING_GLASS, "Find file or window", "Which program has a file open, and which program owns a window");
        self.poll_pick(ui.ctx());
        self.poll_picker(ui.ctx());
        self.sysx.file_job.poll();

        card(ui, |ui| {
            ui.label(semi("Who has this file open?"));
            ui.label(caption("Useful when Windows says a file is in use. Uses the Windows Restart Manager; nothing is closed."));
            let mut go = false;
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.sysx.file_text)
                        .hint_text("e.g. C:\\Users\\me\\Documents\\report.docx")
                        .desired_width(460.0),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                if ui.button(format!("{}  Browse…", icon::FILE)).clicked() {
                    self.sysx.start_pick(ui.ctx(), true);
                }
                if crate::theme::primary_button(ui, !self.sysx.file_job.loading(), "Find").clicked() {
                    go = true;
                }
                if self.sysx.file_job.loading() {
                    crate::theme::spinner(ui);
                }
            });
            if go && !self.sysx.file_job.loading() {
                if demo() {
                    self.sysx.file_done_for = Some(self.sysx.file_text.clone());
                    self.sysx.file_job.data = None;
                    self.sysx.file_job.start(ui.ctx(), || Ok(filelock::who_uses("demo").unwrap_or_default()));
                } else {
                    match filelock::check_file(&self.sysx.file_text) {
                        Ok(p) => {
                            self.sysx.file_done_for = Some(p.clone());
                            self.sysx.file_job.data = None;
                            self.sysx.file_job.start(ui.ctx(), move || filelock::who_uses(&p));
                        }
                        Err(e) => {
                            self.sysx.file_done_for = Some(self.sysx.file_text.clone());
                            self.sysx.file_job.data = Some(Err(e));
                        }
                    }
                }
            }
            if let (Some(f), Some(res)) = (self.sysx.file_done_for.clone(), self.sysx.file_job.data.as_ref()) {
                ui.add_space(6.0);
                match res {
                    Err(e) => {
                        ui.label(RichText::new(e).color(RED()));
                    }
                    Ok(users) if users.is_empty() => {
                        crate::graphics::spot(ui, "empty-results", 112.0);
                        ui.label(RichText::new(format!("No program that Windows can see is using {f}.")).color(GREEN()));
                        ui.label(caption("Programs of other users or some services may not be listed without administrator rights."));
                    }
                    Ok(users) => {
                        ui.label(caption(format!("{} program(s) are using {f}", users.len())));
                        let mut jump = None;
                        TableBuilder::new(ui)
                            .striped(true)
                            .cell_layout(Layout::left_to_right(Align::Center))
                            .column(Column::remainder().at_least(200.0))
                            .column(Column::exact(80.0))
                            .column(Column::exact(110.0))
                            .column(Column::exact(150.0))
                            .header(30.0, |mut h| {
                                for t in ["Program", "PID", "Type", ""] {
                                    h.col(|ui| {
                                        ui.label(RichText::new(t).size(11.5).color(MUTED()));
                                    });
                                }
                            })
                            .body(|body| {
                                body.rows(30.0, users.len(), |mut row| {
                                    let u = &users[row.index()];
                                    row.col(|ui| {
                                        ui.label(&u.name);
                                    });
                                    row.col(|ui| {
                                        crate::theme::num_cell(ui, u.pid.to_string(), MUTED());
                                    });
                                    row.col(|ui| {
                                        ui.label(&u.kind);
                                    });
                                    row.col(|ui| {
                                        if ui.small_button("Show process").clicked() {
                                            jump = Some(u.pid);
                                        }
                                    });
                                });
                            });
                        if let Some(pid) = jump {
                            if self.sampler.exists(pid) {
                                self.select_process(pid);
                                self.tab = Tab::Processes;
                            } else {
                                self.status = format!("PID {pid} is not running any more");
                            }
                        }
                    }
                }
            }
        });

        card(ui, |ui| {
            ui.label(semi("Find a window's process"));
            ui.label(caption("Press the button, then click any window on the screen. Esc cancels."));
            ui.horizontal_wrapped(|ui| {
                if self.sysx.picker.active {
                    crate::theme::spinner(ui);
                    ui.label(RichText::new("Click the window you want to identify… (Esc to cancel)").color(ACCENT()));
                    if ui.button("Cancel").clicked() {
                        self.sysx.picker.cancel();
                    }
                } else if crate::theme::primary_button(ui, true, format!("{}  Find window's process", icon::APP_WINDOW)).clicked() {
                    self.sysx.picked = None;
                    self.sysx.picker.start();
                    ui.ctx().request_repaint();
                }
            });
            if let Some((h, name)) = self.sysx.picked.clone() {
                ui.add_space(6.0);
                kv_grid(
                    ui,
                    "picked_window",
                    &[
                        ("Window title".to_owned(), if h.title.is_empty() { "(no title)".to_owned() } else { h.title.clone() }),
                        ("Window class".to_owned(), h.class.clone()),
                        ("Process".to_owned(), format!("{name} (PID {})", h.pid)),
                    ],
                );
                if ui.button("Open process details").clicked() {
                    if self.sampler.exists(h.pid) {
                        self.select_process(h.pid);
                        self.tab = Tab::Processes;
                    } else {
                        self.status = format!("PID {} is not running any more", h.pid);
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------------ Trust check

    fn vt_controls(&mut self, ui: &mut Ui, path: &str) {
        if !vt::opted_in() && !demo() {
            return;
        }
        let job = self.sysx.vt_jobs.entry(path.to_owned()).or_default();
        job.poll();
        if job.data.is_none() && !job.loading() {
            if ui.small_button("Check on VirusTotal").on_hover_text("Sends only the SHA-256 hash of this file to VirusTotal").clicked() {
                let p = path.to_owned();
                job.start(ui.ctx(), move || {
                    let h = vt::file_sha256(&p)?;
                    vt::lookup(&h)
                });
            }
        } else if job.loading() {
            crate::theme::spinner(ui);
        } else if let Some(res) = job.data.as_ref() {
            match res {
                Ok(r) => {
                    let flagged = r.malicious + r.suspicious;
                    let col = if !r.known {
                        MUTED()
                    } else if flagged > 0 {
                        RED()
                    } else {
                        GREEN()
                    };
                    ui.label(
                        RichText::new(if !r.known {
                            "unknown to VirusTotal".to_owned()
                        } else {
                            format!("{flagged}/{} flagged", r.engines())
                        })
                        .color(col),
                    )
                    .on_hover_text(format!("{}\nSHA-256 {}", r.summary(), r.sha256));
                    let url = vt::report_url(&r.sha256);
                    ui.hyperlink_to("report", url);
                }
                Err(e) => {
                    ui.label(RichText::new("lookup failed").color(AMBER())).on_hover_text(e);
                }
            }
        }
    }

    pub(crate) fn trust_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 14.0;
        let mut refresh = false;
        crate::theme::page_header(
            ui,
            icon::SEAL_CHECK,
            "Trust check",
            "Running programs and startup entries that are unsigned or have a broken signature",
            |ui| {
                refresh = ui.button(format!("{}  Scan again", icon::ARROWS_CLOCKWISE)).clicked();
            },
        );
        self.sysx.trust.poll();
        if refresh && !self.sysx.trust.loading() {
            self.sysx.trust.data = None;
        }
        self.sysx.trust.ensure(ui.ctx(), || Ok(trust::scan()));
        match self.sysx.trust.data.clone() {
            None => crate::theme::loading(ui, "Checking signatures…"),
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(RED()));
            }
            Some(Ok(rep)) => {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    crate::theme::responsive_columns(ui, 3, 250.0, 3, |ui, k| {
                        let running = rep.items.iter().filter(|i| i.source == Source::Running).count();
                        let startup = rep.items.iter().filter(|i| i.source == Source::Startup).count();
                        if k == 0 {
                            crate::theme::stat_tile(
                                ui,
                                icon::WARNING,
                                if rep.items.is_empty() { GREEN() } else { AMBER() },
                                "Worth a look",
                                &rep.items.len().to_string(),
                                &format!("{running} running, {startup} startup"),
                            );
                        } else if k == 1 {
                            crate::theme::stat_tile(
                                ui,
                                icon::PLAY,
                                ACCENT(),
                                "Running programs checked",
                                &rep.running_checked.to_string(),
                                &format!("{} could not be read", rep.unreadable),
                            );
                        } else if k == 2 {
                            crate::theme::stat_tile(
                                ui,
                                icon::PLAY_CIRCLE,
                                VIOLET(),
                                "Startup entries checked",
                                &rep.startup_checked.to_string(),
                                "Run keys, Startup folders, tasks, services",
                            );
                        }
                    });
                });
                card(ui, |ui| {
                    if rep.items.is_empty() {
                        ui.label(
                            RichText::new(format!("{}  Every checked program and startup entry is signed.", icon::CHECK_CIRCLE))
                                .color(GREEN()),
                        );
                    } else {
                        ui.label(caption("Unsigned does not mean harmful: many small tools and scripts are unsigned. Look closer at items in Temp, Downloads or AppData, and at invalid signatures."));
                        let items = rep.items.clone();
                        TableBuilder::new(ui)
                            .striped(true)
                            .cell_layout(Layout::left_to_right(Align::Center))
                            .column(Column::exact(120.0))
                            .column(Column::initial(170.0).at_least(110.0))
                            .column(Column::remainder().at_least(220.0))
                            .column(Column::exact(150.0))
                            .column(Column::exact(110.0))
                            .column(Column::exact(250.0))
                            .header(30.0, |mut h| {
                                for t in ["Where", "Name", "File", "Signature", "Location", "VirusTotal"] {
                                    h.col(|ui| {
                                        ui.label(RichText::new(t).size(11.5).color(MUTED()));
                                    });
                                }
                            })
                            .body(|body| {
                                body.rows(30.0, items.len(), |mut row| {
                                    let it = &items[row.index()];
                                    row.col(|ui| {
                                        ui.label(it.source.label());
                                    });
                                    row.col(|ui| {
                                        ui.label(&it.name);
                                    });
                                    row.col(|ui| {
                                        ui.label(caption(&it.path)).on_hover_text(&it.path);
                                    });
                                    row.col(|ui| {
                                        let col = if it.signature.status == Sig::Invalid { RED() } else { AMBER() };
                                        ui.label(RichText::new(it.signature.status.label()).color(col).strong());
                                    });
                                    row.col(|ui| {
                                        if let Some(h) = it.location_hint {
                                            pill(ui, None, h, AMBER());
                                        }
                                    });
                                    row.col(|ui| {
                                        self.vt_controls(ui, &it.path);
                                    });
                                });
                            });
                    }
                });
            }
        }
        self.vt_settings_card(ui);
    }

    fn vt_settings_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::LOCK_KEY).color(ACCENT()));
                ui.label(semi("VirusTotal hash lookup (optional)"));
                if vt::opted_in() || demo() {
                    pill(ui, Some(icon::CHECK_CIRCLE), "on", GREEN());
                } else {
                    pill(ui, None, "off", MUTED());
                }
            });
            ui.label(caption(
                "When you press \"Check on VirusTotal\", Procwell sends only the SHA-256 fingerprint of that one file to virustotal.com, never the file or its path. VirusTotal shows the fingerprint to its users. Nothing is sent automatically, and MCP clients cannot use this. You need your own free VirusTotal API key.",
            ));
            let saved = vt::key_saved();
            ui.horizontal_wrapped(|ui| {
                ui.label(muted(if saved { "API key: saved in Windows Credential Manager" } else { "API key: not saved" }));
                ui.add(
                    egui::TextEdit::singleline(&mut self.sysx.vt_key_input)
                        .password(true)
                        .hint_text("paste your VirusTotal API key")
                        .desired_width(300.0),
                );
                if ui.button("Save key").clicked() {
                    self.sysx.vt_msg = match vt::save_key(&self.sysx.vt_key_input) {
                        Ok(()) => "Key saved.".to_owned(),
                        Err(e) => format!("Could not save the key: {e}"),
                    };
                    self.sysx.vt_key_input.clear();
                }
                if saved && ui.button("Turn on").clicked() {
                    self.sysx.vt_msg = vt::set_optin(true).err().unwrap_or_else(|| "VirusTotal lookups are on.".to_owned());
                }
                if saved && crate::theme::danger_button(ui, true, "Turn off and delete key").clicked() {
                    self.sysx.vt_confirm_delete = true;
                }
            });
            if !self.sysx.vt_msg.is_empty() {
                ui.label(caption(&self.sysx.vt_msg));
            }
        });
    }

    // ------------------------------------------------------------------ Process details extras

    /// Live CPU, memory and disk charts plus memory detail for the selected process.
    pub(crate) fn detail_live_graphs(&mut self, ui: &mut Ui, pid: u32) {
        if self.sysx.hist_pid != Some(pid) {
            self.sysx_sample();
        }
        let cpu: Vec<f32> = self.sysx.hist.iter().map(|h| h.0).collect();
        let mem: Vec<f32> = self.sysx.hist.iter().map(|h| h.1).collect();
        let io: Vec<f32> = self.sysx.hist.iter().map(|h| h.2).collect();
        ui.add_space(6.0);
        ui.label(semi("Live history (last 2 minutes)"));
        crate::theme::responsive_columns(ui, 3, 250.0, 3, |ui, k| {
            if k == 0 {
                ui.label(caption("CPU"));
                viz_ui::history_chart(ui, "det_cpu", &cpu, 5.0, ACCENT(), 90.0, &|v| format!("{v:.1}%"));
            } else if k == 1 {
                ui.label(caption("Memory"));
                viz_ui::history_chart(ui, "det_mem", &mem, 1.0, VIOLET(), 90.0, &|v| fmt_bytes(v as u64));
            } else if k == 2 {
                ui.label(caption("Disk I/O"));
                viz_ui::history_chart(ui, "det_io", &io, 1024.0, TEAL(), 90.0, &|v| crate::procs::fmt_bps(f64::from(v)));
            }
        });
        if self.sysx.proc_mem.0 != Some(pid) && !self.sysx.proc_mem_job.loading() {
            self.sysx.proc_mem = (Some(pid), None);
            self.sysx.proc_mem_job.data = None;
            self.sysx.proc_mem_job.start(ui.ctx(), move || Ok(meminfo::process_memory(pid)));
        }
        self.sysx.proc_mem_job.poll();
        if let Some(Ok(Some(m))) = self.sysx.proc_mem_job.data.as_ref() {
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Working set"));
                crate::theme::num_cell(ui, fmt_bytes(m.working_set), crate::theme::TEXT());
                ui.add_space(10.0);
                ui.label(muted("Private bytes"));
                crate::theme::num_cell(ui, fmt_bytes(m.private_bytes), crate::theme::TEXT());
                ui.add_space(10.0);
                ui.label(muted("Peak working set"));
                crate::theme::num_cell(ui, fmt_bytes(m.peak_working_set), crate::theme::TEXT());
            });
        }
        ui.horizontal_wrapped(|ui| {
            let path = self.insp.detail.ok().and_then(|d| d.path.clone());
            if let Some(p) = path {
                ui.label(muted("SHA-256"));
                // Hashing runs on a worker thread so a large file never freezes the window.
                let job = self.sysx.vt_hashes.entry(p.clone()).or_default();
                job.poll();
                if job.data.is_none() && !job.loading() && job.loaded_at.is_none() {
                    let pp = p.clone();
                    job.start(ui.ctx(), move || vt::file_sha256(&pp));
                }
                let text = match job.data.as_ref() {
                    Some(Ok(h)) => h.clone(),
                    Some(Err(e)) => e.clone(),
                    None => "calculating…".to_owned(),
                };
                ui.label(num(text.clone()).size(11.5));
                if ui.small_button(format!("{} Copy", icon::COPY)).clicked() {
                    ui.ctx().copy_text(text);
                }
                self.vt_controls(ui, &p);
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------

impl App {
    /// Confirms turning VirusTotal off and deleting the saved key.
    pub(crate) fn vt_delete_dialog(&mut self, ctx: &egui::Context) {
        if !self.sysx.vt_confirm_delete {
            return;
        }
        egui::Window::new("Turn off VirusTotal?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
            ctx,
            |ui| {
                ui.label("Turn off VirusTotal lookups and delete the saved API key from Windows Credential Manager?");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if crate::theme::danger_button(ui, true, "Turn off and delete key").clicked() {
                        self.sysx.vt_msg = match crate::vt::delete_key() {
                            Ok(()) => "VirusTotal lookups are off and the key was deleted.".to_owned(),
                            Err(e) => format!("Could not delete the key: {e}"),
                        };
                        self.sysx.vt_jobs.clear();
                        self.sysx.vt_confirm_delete = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.sysx.vt_confirm_delete = false;
                    }
                });
            },
        );
    }
}

/// Sunburst hierarchy for Memory at the current level.
fn memory_sun(s: &meminfo::SystemMemory, free: u64, b: &Breakdown, level: Option<usize>, tiles: &[Tile]) -> SunNode {
    let leaf = |t: &Tile| SunNode {
        label: t.label.clone(),
        value: t.value,
        value_text: t.value_text.clone(),
        top: t.index,
        can_open: t.can_open,
        selectable: true,
        color: t.color,
        children: Vec::new(),
    };
    let mut children: Vec<SunNode> = tiles.iter().map(leaf).collect();
    let (label, total) = match level {
        None => {
            // Outer ring: what "In use" and "Available" are made of.
            for c in &mut children {
                if c.top == 1 {
                    let mut groups: Vec<(String, u64)> = Vec::new();
                    for p in &b.procs {
                        if let Some(g) = groups.iter_mut().find(|g| g.0.eq_ignore_ascii_case(&p.name)) {
                            g.1 += p.working_set;
                        } else {
                            groups.push((p.name.clone(), p.working_set));
                        }
                    }
                    groups.sort_by_key(|g| std::cmp::Reverse(g.1));
                    c.children = groups
                        .iter()
                        .take(24)
                        .map(|(n, v)| SunNode {
                            label: n.clone(),
                            value: *v as f64,
                            value_text: fmt_bytes(*v),
                            top: 1,
                            can_open: true,
                            selectable: true,
                            color: c.color,
                            children: Vec::new(),
                        })
                        .collect();
                } else if c.top == 0 {
                    let cached = s.cached.min(s.physical_available);
                    c.children = vec![
                        SunNode {
                            label: "Cached (standby)".into(),
                            value: cached as f64,
                            value_text: fmt_bytes(cached),
                            top: 0,
                            can_open: true,
                            selectable: true,
                            color: TEAL(),
                            children: Vec::new(),
                        },
                        SunNode {
                            label: "Free".into(),
                            value: free as f64,
                            value_text: fmt_bytes(free),
                            top: 0,
                            can_open: true,
                            selectable: true,
                            color: GREEN(),
                            children: Vec::new(),
                        },
                    ];
                }
            }
            ("Physical memory", s.physical_total)
        }
        Some(0) => ("Available", s.physical_available),
        Some(_) => ("In use", s.in_use()),
    };
    SunNode {
        label: label.into(),
        value: total as f64,
        value_text: fmt_bytes(total),
        top: 0,
        can_open: false,
        selectable: false,
        color: ACCENT(),
        children,
    }
}
