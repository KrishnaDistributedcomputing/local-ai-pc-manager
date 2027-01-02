//! Pages and panels for the v0.12.0 inspection features: process tree and details, signature
//! column, "find DLL" search, suspend / resume / end tree, the Network page and the Startup
//! entries page. All slow work runs on worker threads through `Job`.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::autoruns::{self, Entry, Kind};
use crate::cmdline::{self, LocalCommandLine};
use crate::icons as icon;
use crate::inspect::{self, Detail, Sig, SigInfo};
use crate::manage::{Job, Reload};
use crate::netconn::{self, Endpoint, ProtoFilter};
use crate::procs::{self, Protection};
use crate::theme::{caption, card, muted, num, page_title, pill, semi, ACCENT, AMBER, GREEN, MUTED, RED};
use crate::App;

/// A confirmed action waiting for the user's yes.
#[derive(Clone, Debug)]
pub enum Pending {
    Suspend {
        pid: u32,
        name: String,
        created: Option<u64>,
    },
    Resume {
        pid: u32,
        name: String,
        created: Option<u64>,
    },
    /// `members` are snapshotted at dialog open (pid, image, creation); execute never rediscovers children.
    EndTree {
        pid: u32,
        name: String,
        created: Option<u64>,
        members: Vec<procs::TreeMember>,
    },
}

pub type FindResult = (Vec<(u32, Vec<String>)>, usize);

pub struct InspectUi {
    pub tree: bool,
    pub filter: String,
    pub detail: Job<Detail>,
    pub detail_pid: Option<u32>,
    /// Local-only command line (never shared with MCP / Detail / snapshots).
    /// The job payload includes the (pid, creation) key so a late result cannot attach to another process.
    pub cmdline: Job<(crate::cmdline::CmdlineKey, LocalCommandLine)>,
    pub cmdline_key: Option<crate::cmdline::CmdlineKey>,
    pub cmdline_reveal: bool,
    /// Latest batch of signature results (merged into `sig_cache` on poll).
    pub sigs: Job<SigBatch>,
    pub sig_cache: HashMap<u32, SigInfo>,
    /// Path → signature (lowercase key). Shared across PIDs that run the same image.
    pub sig_path_cache: HashMap<String, SigInfo>,
    /// PIDs already verified (or marked unavailable) for this pass.
    pub sig_done: HashSet<u32>,
    /// Bumped whenever `sig_cache` changes so list label caches can refresh.
    pub sig_cache_gen: u64,
    pub find_query: String,
    pub find: Job<FindResult>,
    pub find_done_for: Option<String>,
    pub pending: Option<Pending>,
    pub net: Job<Vec<Endpoint>>,
    pub net_filter: ProtoFilter,
    pub net_query: String,
    pub autoruns: Job<Vec<Entry>>,
    pub auto_query: String,
    pub only_unsigned: bool,
}

impl Default for InspectUi {
    fn default() -> Self {
        Self {
            tree: false,
            filter: String::new(),
            detail: Job::new(),
            detail_pid: None,
            cmdline: Job::new(),
            cmdline_key: None,
            cmdline_reveal: false,
            sigs: Job::new(),
            sig_cache: HashMap::new(),
            sig_path_cache: HashMap::new(),
            sig_done: HashSet::new(),
            sig_cache_gen: 0,
            find_query: String::new(),
            find: Job::new(),
            find_done_for: None,
            pending: None,
            net: Job::new(),
            net_filter: ProtoFilter::All,
            net_query: String::new(),
            autoruns: Job::new(),
            auto_query: String::new(),
            only_unsigned: false,
        }
    }
}

pub(crate) fn sig_color(s: Sig) -> Color32 {
    match s {
        Sig::Signed | Sig::SignedCatalog => GREEN(),
        Sig::Unsigned | Sig::Invalid => AMBER(),
        _ => MUTED(),
    }
}

pub(crate) fn sig_text(i: &SigInfo) -> String {
    match &i.signer {
        Some(s) if i.status.is_signed() || i.status == Sig::Invalid => format!("{}: {s}", i.status.label()),
        _ => i.status.label().to_owned(),
    }
}

/// How many PIDs to verify per background batch (visible rows first).
const SIG_BATCH: usize = 24;
/// Worker threads inside one batch (WinVerifyTrust is blocking; keep this small).
const SIG_WORKERS: usize = 3;

/// Height still visible below the current cursor. Inside the Processes page scroll
/// area `available_height()` is unbounded, so the clip rectangle (the viewport) is used.
pub(crate) fn visible_below(ui: &Ui) -> f32 {
    let below = ui.clip_rect().bottom() - ui.cursor().top();
    if below.is_finite() && below > 0.0 {
        below.min(ui.available_height())
    } else {
        ui.available_height()
    }
}

/// Order PIDs so `prefer` comes first (visible rows), then the rest, without duplicates.
fn prioritize_pids(prefer: &[u32], all: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(all.len());
    let mut seen = HashSet::with_capacity(all.len());
    for &p in prefer.iter().chain(all.iter()) {
        if seen.insert(p) {
            out.push(p);
        }
    }
    out
}

/// One batch result: per-PID status plus any new path → signature entries for the UI cache.
pub struct SigBatch {
    pub by_pid: HashMap<u32, SigInfo>,
    pub by_path: HashMap<String, SigInfo>,
}

/// Resolve image paths then verify signatures for a small batch. Uses [`inspect::exe_path`]
/// (cheap) instead of a full `proc_meta` refresh, and bounded parallel WinVerifyTrust.
fn verify_sig_batch(pids: Vec<u32>, mut by_path: HashMap<String, SigInfo>) -> SigBatch {
    let mut pid_path: Vec<(u32, Option<String>)> = Vec::with_capacity(pids.len());
    let mut need: Vec<String> = Vec::new();
    let mut need_seen = HashSet::new();
    for pid in pids {
        match inspect::exe_path(pid) {
            Some(path) if !path.is_empty() => {
                let key = path.to_ascii_lowercase();
                if !by_path.contains_key(&key) && need_seen.insert(key) {
                    need.push(path.clone());
                }
                pid_path.push((pid, Some(path)));
            }
            _ => pid_path.push((pid, None)),
        }
    }
    if !need.is_empty() {
        for (p, info) in inspect::signatures_parallel(&need, SIG_WORKERS) {
            by_path.insert(p.to_ascii_lowercase(), info);
        }
    }
    let mut by_pid = HashMap::with_capacity(pid_path.len());
    let mut new_paths = HashMap::new();
    for (pid, path) in pid_path {
        match path {
            Some(path) => {
                let key = path.to_ascii_lowercase();
                let info = by_path.get(&key).cloned().unwrap_or(SigInfo { status: Sig::Unavailable, signer: None });
                new_paths.insert(key, info.clone());
                by_pid.insert(pid, info);
            }
            None => {
                by_pid.insert(pid, SigInfo { status: Sig::Unavailable, signer: None });
            }
        }
    }
    SigBatch { by_pid, by_path: new_paths }
}

impl App {
    // ------------------------------------------------------------------ Processes: tree, details

    /// Progressive signature checks: visible PIDs first, path-cached, bounded parallel workers.
    /// Never blocks the UI thread; at most one batch job runs at a time.
    pub(crate) fn ensure_signatures(&mut self, ctx: &egui::Context, prefer: &[u32], all: &[u32]) {
        self.insp.sigs.poll();
        match self.insp.sigs.data.take() {
            Some(Ok(batch)) => {
                for (path, info) in batch.by_path {
                    self.insp.sig_path_cache.insert(path, info);
                }
                for (pid, info) in batch.by_pid {
                    self.insp.sig_done.insert(pid);
                    self.insp.sig_cache.insert(pid, info);
                }
                // Bump so the list label cache rebuilds after each batch (visible rows fill in).
                self.insp.sig_cache_gen = self.insp.sig_cache_gen.saturating_add(1);
                self.insp.sigs.loaded_at = Some(crate::procs::local_time_label());
                self.insp.sigs.loaded_instant = Some(std::time::Instant::now());
            }
            Some(Err(_)) => {
                // Leave checked set alone so a later pass can retry; still clear the slot.
                self.insp.sigs.loaded_at = Some(crate::procs::local_time_label());
                self.insp.sigs.loaded_instant = Some(std::time::Instant::now());
            }
            None => {}
        }

        if self.insp.sigs.loading() {
            return;
        }

        let ordered = prioritize_pids(prefer, all);
        let mut batch: Vec<u32> = Vec::new();
        for pid in ordered {
            if self.insp.sig_done.contains(&pid) || self.insp.sig_cache.contains_key(&pid) {
                continue;
            }
            batch.push(pid);
            if batch.len() >= SIG_BATCH {
                break;
            }
        }
        if batch.is_empty() {
            return;
        }

        // Snapshot of path hits known so far (cheap clone of a small map after the first batches).
        let path_hit = self.insp.sig_path_cache.clone();
        self.insp.sigs.start(ctx, move || Ok(verify_sig_batch(batch, path_hit)));
    }

    /// Clears PID results and re-queues checks (path results stay in `signature_of`'s disk cache
    /// unless the file changed). Visible rows are preferred on the next `ensure_signatures` call.
    pub(crate) fn refresh_signatures(&mut self, ctx: &egui::Context) {
        if self.insp.sigs.loading() {
            return;
        }
        self.insp.sigs.data = None;
        self.insp.sigs.loaded_at = None;
        self.insp.sigs.loaded_instant = None;
        self.insp.sig_cache.clear();
        self.insp.sig_path_cache.clear();
        self.insp.sig_done.clear();
        self.insp.sig_cache_gen = self.insp.sig_cache_gen.saturating_add(1);
        let prefer: Vec<u32> = self.sampler.rows.iter().take(SIG_BATCH).map(|r| r.pid).collect();
        let all: Vec<u32> = self.sampler.rows.iter().map(|r| r.pid).collect();
        self.ensure_signatures(ctx, &prefer, &all);
    }

    pub(crate) fn sig_of(&self, pid: u32) -> SigInfo {
        self.insp.sig_cache.get(&pid).cloned().unwrap_or_default()
    }

    /// Toolbar under the process actions: list/tree switch, filter, find DLL, refresh signatures.
    pub(crate) fn inspect_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(muted("View"));
            ui.selectable_value(&mut self.insp.tree, false, "List");
            ui.selectable_value(&mut self.insp.tree, true, "Tree");
            ui.add_space(8.0);
            ui.label(muted("Filter"));
            ui.add(egui::TextEdit::singleline(&mut self.insp.filter).hint_text("name or PID").desired_width(160.0));
            ui.add_space(8.0);
            if ui
                .button(format!("{}  Check signatures", icon::SEAL_CHECK))
                .on_hover_text("Check the digital signature of every process again")
                .clicked()
            {
                self.refresh_signatures(ui.ctx());
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(muted("Find DLL or file"));
            let r = ui.add(egui::TextEdit::singleline(&mut self.insp.find_query).hint_text("e.g. version.dll").desired_width(180.0));
            let go = ui.button("Find").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go && !self.insp.find_query.trim().is_empty() && !self.insp.find.loading() {
                let q = self.insp.find_query.clone();
                let pids: Vec<u32> = self.sampler.rows.iter().map(|r| r.pid).collect();
                self.insp.find_done_for = Some(q.clone());
                self.insp.find.data = None;
                self.insp.find.start(ui.ctx(), move || Ok(inspect::find_module(&q, &pids)));
            }
            if self.insp.find.loading() {
                crate::theme::spinner(ui);
            }
        });
        self.insp.find.poll();
        if let (Some(q), Some(res)) = (self.insp.find_done_for.clone(), self.insp.find.data.as_ref()) {
            match res {
                Ok((hits, unreadable)) => {
                    let names: HashMap<u32, String> = self.sampler.rows.iter().map(|r| (r.pid, r.name.clone())).collect();
                    let mut pick = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(caption(format!("{} process(es) have a module matching \"{q}\"", hits.len())));
                        if *unreadable > 0 {
                            ui.label(caption(format!("({unreadable} could not be read: protected or access denied)")));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (pid, mods) in hits.iter().take(60) {
                            let n = names.get(pid).cloned().unwrap_or_default();
                            if ui.small_button(format!("{n} ({pid})")).on_hover_text(mods.join("\n")).clicked() {
                                pick = Some(*pid);
                            }
                        }
                    });
                    if let Some(p) = pick {
                        self.select_process(p);
                    }
                }
                Err(e) => {
                    ui.label(RichText::new(e).color(RED()));
                }
            }
        }
    }

    /// Extra buttons for the selected process: details, suspend, resume, end tree.
    pub(crate) fn inspect_actions(&mut self, ui: &mut Ui, pid: u32, name: &str, prot: Protection) {
        let created = self.selected.as_ref().and_then(|s| s.created);
        let busy = self.proc_ops.running > 0;
        let can = prot != Protection::Critical && !busy;
        if ui.add_enabled(can, egui::Button::new("Suspend")).on_hover_text("Pause all threads of this process").clicked() {
            self.insp.pending = Some(Pending::Suspend { pid, name: name.to_owned(), created });
        }
        if ui.add_enabled(can, egui::Button::new("Resume")).on_hover_text("Let a suspended process run again").clicked() {
            self.insp.pending = Some(Pending::Resume { pid, name: name.to_owned(), created });
        }
        if crate::theme::danger_button(ui, can, "End process tree…")
            .on_hover_text("End this process and every process it started. Asks first.")
            .clicked()
        {
            // One Toolhelp (or preview) enumeration for links+image; opens only for creation.
            // Root identity stays the selection. If the PID was reused since the click, abort.
            let selected = procs::TreeMember { pid, name: name.to_owned(), created };
            let entries = procs::process_tree_entries();
            match procs::snapshot_end_tree(&selected, &entries, procs::process_identity) {
                Ok((root, members)) => {
                    self.insp.pending = Some(Pending::EndTree { pid: root.pid, name: root.name, created: root.created, members });
                }
                Err(e) => {
                    self.status = e;
                }
            }
        }
    }

    pub(crate) fn pending_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = self.insp.pending.clone() else { return };
        let mut close = false;
        let title = match &p {
            Pending::Suspend { .. } => "Suspend process?",
            Pending::Resume { .. } => "Resume process?",
            Pending::EndTree { .. } => "End process tree?",
        };
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            match &p {
                Pending::Suspend { pid, name, .. } => {
                    ui.label(format!("Suspend {name} (PID {pid})? It stops running until you resume it. Suspending a program that others depend on can freeze them."));
                }
                Pending::Resume { pid, name, .. } => {
                    ui.label(format!("Resume {name} (PID {pid})?"));
                }
                Pending::EndTree { pid, name, members, .. } => {
                    ui.label(format!("End {name} (PID {pid}) and its {} child process(es)? Unsaved data in them will be lost.", members.len()));
                    for m in members.iter().take(15) {
                        ui.label(caption(format!("{} ({})", m.name, m.pid)));
                    }
                    if members.len() > 15 {
                        ui.label(caption(format!("… and {} more", members.len() - 15)));
                    }
                    let protected: Vec<String> = members
                        .iter()
                        .filter(|m| procs::protection(m.pid, &m.name) == Protection::Critical)
                        .map(|m| m.name.clone())
                        .collect();
                    if !protected.is_empty() {
                        ui.label(RichText::new(format!("Protected processes in this tree are skipped: {}", protected.join(", "))).color(AMBER()));
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Confirm").clicked() {
                    self.run_pending(ctx, p.clone());
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.insp.pending = None;
        }
    }

    fn run_pending(&mut self, ctx: &egui::Context, p: Pending) {
        if self.proc_ops.running > 0 {
            self.status = "A process action is already running".to_owned();
            return;
        }
        match p {
            Pending::Suspend { pid, name, created } => {
                self.status = format!("Suspending {name}…");
                self.proc_ops.run(ctx, Reload::Processes, move || {
                    procs::suspend(pid, &name, created)?;
                    Ok(format!("Suspended {name} (PID {pid})"))
                });
            }
            Pending::Resume { pid, name, created } => {
                self.status = format!("Resuming {name}…");
                self.proc_ops.run(ctx, Reload::Processes, move || {
                    procs::resume(pid, &name, created)?;
                    Ok(format!("Resumed {name} (PID {pid})"))
                });
            }
            Pending::EndTree { pid, name, created, members } => {
                self.status = format!("Ending {name} and its children…");
                self.proc_ops.run(ctx, Reload::EndedProcess, move || {
                    // Only the snapshotted members: open by pid, verify creation+image, skip mismatches.
                    let mut ended = 0;
                    let mut failed = Vec::new();
                    let mut skipped = Vec::new();
                    for m in members.iter().rev() {
                        if procs::protection(m.pid, &m.name) == Protection::Critical {
                            skipped.push(format!("{} ({})", m.name, m.pid));
                            continue;
                        }
                        match procs::terminate(m.pid, &m.name, m.created) {
                            Ok(()) => ended += 1,
                            Err(e) => {
                                let low = e.to_ascii_lowercase();
                                if low.contains("now belongs")
                                    || low.contains("could not be verified")
                                    || low.contains("could not be identified")
                                {
                                    skipped.push(format!("{} ({}): {e}", m.name, m.pid));
                                } else {
                                    failed.push(format!("{} ({}): {e}", m.name, m.pid));
                                }
                            }
                        }
                    }
                    procs::terminate(pid, &name, created).map_err(|e| format!("could not end {name} (PID {pid}): {e}"))?;
                    let mut msg = format!("Ended {name} (PID {pid}) and {ended} child process(es)");
                    if !skipped.is_empty() {
                        msg.push_str(&format!("; skipped: {}", skipped.join("; ")));
                    }
                    if !failed.is_empty() {
                        msg.push_str(&format!("; {} could not be ended: {}", failed.len(), failed.join("; ")));
                    }
                    Ok(msg)
                });
            }
        }
    }

    /// Details of the selected process. `created` is the FILETIME taken at selection (identity).
    pub(crate) fn detail_panel(&mut self, ui: &mut Ui, pid: u32, name: &str, created: Option<u64>) {
        self.insp.detail.poll();
        self.insp.cmdline.poll();
        // Drop a late Reveal that belongs to a different process (or a reused PID).
        if let Some(Ok((key, _))) = self.insp.cmdline.data.as_ref() {
            if !crate::cmdline::cmdline_result_matches((pid, created), *key) {
                self.insp.cmdline.data = None;
                self.insp.cmdline_reveal = false;
            }
        }
        if self.insp.detail_pid != Some(pid) && !self.insp.detail.loading() {
            self.insp.detail_pid = Some(pid);
            self.insp.detail.data = None;
            let n = name.to_owned();
            self.insp.detail.start(ui.ctx(), move || Ok(inspect::detail(pid, &n)));
        }
        let want = Some((pid, created));
        if self.insp.cmdline_key != want {
            self.insp.cmdline.abandon();
            self.insp.cmdline_key = want;
            self.insp.cmdline.data = None;
            self.insp.cmdline_reveal = false;
        }
        card(ui, |ui| {
            ui.label(semi(format!("Details: {name} (PID {pid})")));
            let Some(res) = self.insp.detail.data.as_ref() else {
                ui.horizontal(|ui| {
                    crate::theme::spinner(ui);
                    ui.label(muted("Reading…"));
                });
                return;
            };
            let d = match res {
                Ok(d) => d,
                Err(e) => {
                    ui.label(RichText::new(e).color(RED()));
                    return;
                }
            };
            if d.gone {
                ui.label(muted("This process has ended."));
            }
            let row = |ui: &mut Ui, k: &str, v: String| {
                ui.label(muted(k));
                ui.label(v);
                ui.end_row();
            };
            egui::Grid::new("proc_detail").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                row(ui, "Image path", d.path.clone().or_else(|| d.path_note.clone()).unwrap_or_else(|| "-".into()));
                row(ui, "Started", d.started.clone().unwrap_or_else(|| "-".into()));
                row(ui, "Threads", d.threads.map_or_else(|| "-".into(), |n| n.to_string()));
                row(ui, "Handles", d.handles.map_or_else(|| inspect::ACCESS_DENIED.into(), |n| n.to_string()));
                row(ui, "Integrity level", d.integrity.clone().or_else(|| d.integrity_note.clone()).unwrap_or_else(|| "-".into()));
                ui.label(muted("Signature"));
                ui.label(RichText::new(sig_text(&d.signature)).color(sig_color(d.signature.status)));
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.label(caption("Command line (local only — never exported, never logged, never sent to Chat or MCP). May contain secrets."));
            match self.insp.cmdline.data.as_ref() {
                None if self.insp.cmdline.loading() => {
                    ui.horizontal(|ui| {
                        crate::theme::spinner(ui);
                        ui.label(muted("Reading command line…"));
                    });
                }
                None => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(muted("Hidden until you choose Reveal."));
                        let reveal = ui.small_button("Reveal");
                        reveal.clone().widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Reveal command line"));
                        if reveal.clicked() && !self.insp.cmdline.loading() {
                            self.insp.cmdline_reveal = true;
                            let n = name.to_owned();
                            let key = (pid, created);
                            // Fetch only on Reveal: LocalCommandLine never enters Detail or MCP.
                            self.insp.cmdline.start(ui.ctx(), move || Ok((key, cmdline::read(pid, &n, created))));
                        }
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(RED()));
                }
                Some(Ok((_, LocalCommandLine::Available { text, truncated }))) => {
                    let truncated = *truncated;
                    let shown = if self.insp.cmdline_reveal {
                        text.clone()
                    } else if text.chars().count() > 48 {
                        "••••••••  (hidden)".to_owned()
                    } else {
                        "••••  (hidden)".to_owned()
                    };
                    let mut clear = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(caption(shown));
                        let label = if self.insp.cmdline_reveal { "Hide" } else { "Reveal" };
                        let resp = ui.small_button(label);
                        resp.clone().widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                true,
                                if self.insp.cmdline_reveal { "Hide command line" } else { "Reveal command line" },
                            )
                        });
                        if resp.clicked() {
                            if self.insp.cmdline_reveal {
                                self.insp.cmdline_reveal = false;
                                clear = true;
                            } else {
                                self.insp.cmdline_reveal = true;
                            }
                        }
                    });
                    if clear {
                        self.insp.cmdline.data = None;
                    } else if truncated && self.insp.cmdline_reveal {
                        ui.label(muted("The command line was truncated for display."));
                    }
                }
                Some(Ok((_, other))) => {
                    ui.label(caption(other.label()));
                }
            }
            let title = format!("Loaded modules ({})", d.modules.len());
            egui::CollapsingHeader::new(title).id_salt("mods").show(ui, |ui| {
                if let Some(n) = &d.modules_note {
                    ui.label(muted(n));
                }
                egui::ScrollArea::vertical().max_height(220.0).id_salt("mods_scroll").show(ui, |ui| {
                    for m in &d.modules {
                        ui.label(caption(format!("{}  —  {}", m.name, m.path))).on_hover_text(&m.path);
                    }
                });
            });
        });
        // v0.14.0: live CPU, memory and disk charts, plus the file hash.
        card(ui, |ui| {
            self.detail_live_graphs(ui, pid);
        });
    }

    /// The process table as a tree.
    pub(crate) fn process_tree_table(&mut self, ui: &mut Ui) {
        let rows = self.sorted_rows();
        let by_pid: HashMap<u32, &procs::ProcRow> = rows.iter().map(|r| (r.pid, r)).collect();
        // Stable order: by name, so the tree does not jump as CPU numbers change.
        let mut pids: Vec<u32> = rows.iter().map(|r| r.pid).collect();
        pids.sort_by_key(|p| by_pid[p].name.to_ascii_lowercase());
        let keep: Option<HashSet<u32>> = if self.insp.filter.trim().is_empty() {
            None
        } else {
            Some(pids.iter().copied().filter(|p| inspect::matches_query(&by_pid[p].name, *p, &self.insp.filter)).collect())
        };
        let lines = inspect::build_tree(&pids, &self.sampler.parents, &self.sampler.started, keep.as_ref());
        let selected_pid = self.selected.as_ref().map(|s| s.pid);
        let mut clicked = None;
        let sigs: HashMap<u32, SigInfo> = lines.iter().map(|l| (l.pid, self.sig_of(l.pid))).collect();
        // Leave room below the tree for the details of the selected process.
        let visible = visible_below(ui);
        let tree_height = if self.selected.is_some() { (visible - 330.0).max(200.0) } else { visible - 8.0 };
        TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(tree_height)
            .column(Column::remainder().at_least(220.0))
            .column(Column::exact(70.0))
            .column(Column::exact(70.0))
            .column(Column::exact(90.0))
            .column(Column::exact(190.0))
            .header(30.0, |mut h| {
                for t in ["Process", "PID", "CPU", "Memory", "Signature"] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).size(11.5).color(MUTED()));
                    });
                }
            })
            .body(|body| {
                body.rows(28.0, lines.len(), |mut row| {
                    let l = lines[row.index()];
                    let Some(r) = by_pid.get(&l.pid) else { return };
                    row.set_selected(selected_pid == Some(l.pid));
                    row.col(|ui| {
                        ui.add_space(4.0 + l.depth as f32 * 16.0);
                        if l.children > 0 {
                            ui.label(RichText::new(icon::CARET_DOWN).size(11.0).color(MUTED()));
                        }
                        ui.label(&r.name);
                    });
                    row.col(|ui| {
                        ui.label(num(r.pid.to_string()).color(MUTED()));
                    });
                    row.col(|ui| {
                        crate::theme::num_cell(ui, crate::procs::fmt_percent(r.cpu), crate::theme::TEXT());
                    });
                    row.col(|ui| {
                        crate::theme::num_cell(ui, procs::fmt_bytes(r.mem_bytes), crate::theme::TEXT());
                    });
                    row.col(|ui| {
                        let s = &sigs[&l.pid];
                        let t = RichText::new(s.status.label()).color(sig_color(s.status));
                        ui.label(if s.status.is_warning() { t.strong() } else { t }).on_hover_text(sig_text(s));
                    });
                    if row.response().clicked() {
                        clicked = Some(l.pid);
                    }
                });
            });
        if let Some(p) = clicked {
            self.select_process(p);
        }
    }

    // ------------------------------------------------------------------ Network page

    pub(crate) fn network_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 12.0;
        page_title(ui, icon::NETWORK, "Network", "TCP and UDP endpoints per process (read-only)");
        self.insp.net.poll();
        if self.insp.net.data.is_none() && !self.insp.net.loading() {
            self.insp.net.start(ui.ctx(), netconn::endpoints);
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for f in [ProtoFilter::All, ProtoFilter::Tcp, ProtoFilter::Udp, ProtoFilter::Listening] {
                    ui.selectable_value(&mut self.insp.net_filter, f, f.label());
                }
                ui.add_space(8.0);
                ui.label(muted("Search"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.insp.net_query)
                        .hint_text("process, PID, address, port, state")
                        .desired_width(240.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Refresh").clicked() && !self.insp.net.loading() {
                        self.insp.net.data = None;
                        self.insp.net.start(ui.ctx(), netconn::endpoints);
                    }
                });
            });
        });
        let Some(res) = self.insp.net.data.as_ref() else {
            ui.horizontal(|ui| {
                crate::theme::spinner(ui);
                ui.label(muted("Reading network endpoints…"));
            });
            return;
        };
        let all = match res {
            Ok(v) => v,
            Err(e) => {
                ui.label(RichText::new(e).color(RED()));
                return;
            }
        };
        let shown = netconn::filter(all, self.insp.net_filter, &self.insp.net_query);
        ui.label(caption(format!("{} of {} endpoints", shown.len(), all.len())));
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(50.0))
            .column(Column::remainder().at_least(150.0))
            .column(Column::remainder().at_least(150.0))
            .column(Column::exact(100.0))
            .column(Column::exact(64.0))
            .column(Column::exact(170.0))
            .header(30.0, |mut h| {
                for t in ["Proto", "Local", "Remote", "State", "PID", "Process"] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).size(11.5).color(MUTED()));
                    });
                }
            })
            .body(|body| {
                body.rows(26.0, shown.len(), |mut row| {
                    let e = shown[row.index()];
                    row.col(|ui| {
                        ui.label(e.proto.label());
                    });
                    row.col(|ui| {
                        ui.label(num(e.local()));
                    });
                    row.col(|ui| {
                        ui.label(num(e.remote()));
                    });
                    row.col(|ui| {
                        ui.label(&e.state);
                    });
                    row.col(|ui| {
                        ui.label(num(e.pid.to_string()).color(MUTED()));
                    });
                    row.col(|ui| {
                        ui.label(&e.process);
                    });
                });
            });
    }

    // ------------------------------------------------------------------ Startup entries page

    pub(crate) fn autoruns_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 12.0;
        page_title(
            ui,
            icon::PLAY_CIRCLE,
            "Startup entries",
            "What starts automatically: Run keys, Startup folders, logon and boot tasks, auto-start services (read-only)",
        );
        self.insp.autoruns.poll();
        self.insp.autoruns.ensure_ttl(ui.ctx(), std::time::Duration::from_secs(300), || Ok(autoruns::collect()));
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Search"));
                ui.add(egui::TextEdit::singleline(&mut self.insp.auto_query).hint_text("name, program, location").desired_width(240.0));
                ui.checkbox(&mut self.insp.only_unsigned, "Only unsigned or invalid");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Refresh").clicked() && !self.insp.autoruns.loading() {
                        self.insp.autoruns.data = None;
                        self.insp.autoruns.start(ui.ctx(), || Ok(autoruns::collect()));
                    }
                });
            });
        });
        let Some(res) = self.insp.autoruns.data.as_ref() else {
            ui.horizontal(|ui| {
                crate::theme::spinner(ui);
                ui.label(muted("Reading startup entries and checking signatures…"));
            });
            return;
        };
        let all = match res {
            Ok(v) => v,
            Err(e) => {
                ui.label(RichText::new(e).color(RED()));
                return;
            }
        };
        let shown: Vec<&Entry> = all
            .iter()
            .filter(|e| autoruns::matches(e, &self.insp.auto_query))
            .filter(|e| !self.insp.only_unsigned || e.signature.status.is_warning())
            .collect();
        ui.horizontal_wrapped(|ui| {
            ui.label(caption(format!("{} of {} entries", shown.len(), all.len())));
            let u = autoruns::unsigned_count(all);
            if u > 0 {
                pill(ui, Some(icon::WARNING), &format!("{u} unsigned or invalid"), AMBER());
            }
        });
        let _ = ACCENT();
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(Layout::left_to_right(Align::Center))
            // Minimum widths fit a 1024 pt wide window; wider windows grow the program column.
            .column(Column::exact(104.0))
            .column(Column::exact(130.0))
            .column(Column::initial(140.0).at_least(90.0))
            .column(Column::remainder().at_least(170.0))
            .column(Column::exact(130.0))
            .header(30.0, |mut h| {
                for t in ["Type", "Location", "Name", "Program", "Signature"] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).size(11.5).color(MUTED()));
                    });
                }
            })
            .body(|body| {
                body.rows(26.0, shown.len(), |mut row| {
                    let e = shown[row.index()];
                    row.col(|ui| {
                        ui.label(e.kind.label());
                    });
                    row.col(|ui| {
                        ui.label(caption(&e.location)).on_hover_text(&e.location);
                    });
                    row.col(|ui| {
                        let t = if e.enabled { e.name.clone() } else { format!("{} (disabled)", e.name) };
                        ui.label(t);
                    });
                    row.col(|ui| {
                        ui.label(caption(e.program.as_str())).on_hover_text(e.program.as_str());
                    });
                    row.col(|ui| {
                        let s = &e.signature;
                        let t = RichText::new(sig_text(s)).color(sig_color(s.status));
                        ui.label(if s.status.is_warning() { t.strong() } else { t });
                    });
                });
            });
        let _ = Kind::RunKey;
    }
}

#[cfg(test)]
mod sig_queue_tests {
    use super::prioritize_pids;

    #[test]
    fn visible_pids_are_checked_before_the_rest() {
        let prefer = [5, 7, 9];
        let all = [1, 5, 2, 7, 3, 9, 4];
        assert_eq!(prioritize_pids(&prefer, &all), vec![5, 7, 9, 1, 2, 3, 4]);
    }
}
