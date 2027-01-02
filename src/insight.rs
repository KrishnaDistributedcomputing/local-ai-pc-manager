//! "What is using your PC" (v0.9.7): the usage history and the running programs, in plain words.
//!
//! The Dashboard shows one card with a sentence such as *CPU was at 90% or more for 12% of the
//! 4 days on record, mostly around 4 PM*, and the three programs that use the most CPU and memory
//! right now, with every instance of a program added together (Edge is 39 processes). The buttons
//! only open the existing Processes page with that program selected (where ending or lowering a
//! process still asks first) or ask Chat to explain it. Nothing is ended from here.
//!
//! The text and the grouping are pure functions (tested in `insight/tests.rs`); `insight_card`
//! only draws them.
use std::collections::HashMap;

use eframe::egui::{self, Align, Layout, Ui};

use crate::icons as icon;
use crate::procs::{fmt_bytes, ProcRow};
use crate::theme::{caption, card, h2, icon_badge, muted, semi, AMBER};
use crate::usage::{Busy, Metric, Range, Stat};
use crate::App;

/// A minute counts as "busy" at this CPU average.
pub const CPU_BUSY_PCT: f32 = 90.0;
/// A minute counts as "tight" at this memory average.
pub const RAM_TIGHT_PCT: f32 = 85.0;
/// Say nothing about a metric before this many minutes of readings (about 20 minutes).
pub const MIN_MINUTES: usize = 20;
/// How many programs are listed for each of CPU and memory.
pub const TOP: usize = 3;

/// Maps a process image name to a product-style label (demo/Linux lookup table; Windows may use richer sources later).
pub fn friendly_process_name(exe: &str) -> String {
    let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let key = base.to_ascii_lowercase();
    let mapped = match key.as_str() {
        "msedge.exe" => "Microsoft Edge",
        "chrome.exe" => "Google Chrome",
        "firefox.exe" => "Mozilla Firefox",
        "brave.exe" => "Brave",
        "procwell.exe" => "Procwell",
        "msmpeng.exe" => "Microsoft Defender",
        "explorer.exe" => "File Explorer",
        "code.exe" => "Visual Studio Code",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped.to_owned();
    }
    base.strip_suffix(".exe").or(base.strip_suffix(".EXE")).unwrap_or(base).to_owned()
}

/// All the processes with one name, added together.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Name as Windows shows it, from the largest instance.
    pub name: String,
    /// Plain-language label for insight copy and lists.
    pub friendly_name: String,
    /// Percent of the whole CPU (like Task Manager), summed over the instances.
    pub cpu: f32,
    pub mem_bytes: u64,
    pub count: usize,
    /// The instance that uses the most CPU, for the "Review" button.
    pub top_cpu_pid: u32,
    /// The instance that holds the most memory.
    pub top_mem_pid: u32,
    /// True when one instance is this app.
    pub is_self: bool,
}

/// Adds the rows of each program together (case-insensitive name), biggest first by `by`.
pub fn groups(rows: &[ProcRow], self_pid: u32) -> Vec<Group> {
    let mut map: HashMap<String, Group> = HashMap::new();
    let mut best: HashMap<String, (f32, u64)> = HashMap::new();
    for r in rows {
        let key = r.name.to_ascii_lowercase();
        let g = map.entry(key.clone()).or_insert_with(|| Group {
            name: r.name.clone(),
            friendly_name: friendly_process_name(&r.name),
            cpu: 0.0,
            mem_bytes: 0,
            count: 0,
            top_cpu_pid: r.pid,
            top_mem_pid: r.pid,
            is_self: false,
        });
        let b = best.entry(key).or_insert((-1.0, 0));
        if r.cpu > b.0 {
            b.0 = r.cpu;
            g.top_cpu_pid = r.pid;
        }
        if r.mem_bytes >= b.1 {
            b.1 = r.mem_bytes;
            g.top_mem_pid = r.pid;
        }
        g.cpu += r.cpu.max(0.0);
        g.mem_bytes += r.mem_bytes;
        g.count += 1;
        g.is_self |= r.pid == self_pid;
    }
    map.into_values().collect()
}

/// The `n` programs that use the most CPU (those below 0.5% are left out: they are not "using" it).
pub fn top_cpu(groups: &[Group], n: usize) -> Vec<Group> {
    let mut v: Vec<Group> = groups.iter().filter(|g| g.cpu >= 0.5).cloned().collect();
    v.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then_with(|| a.name.cmp(&b.name)));
    v.truncate(n);
    v
}

/// The `n` programs that hold the most memory.
pub fn top_mem(groups: &[Group], n: usize) -> Vec<Group> {
    let mut v: Vec<Group> = groups.iter().filter(|g| g.mem_bytes > 0).cloned().collect();
    v.sort_by(|a, b| b.mem_bytes.cmp(&a.mem_bytes).then_with(|| a.name.cmp(&b.name)));
    v.truncate(n);
    v
}

/// "4 PM", "12 AM".
pub fn hour_text(h: u8) -> String {
    let h = h % 24;
    let (n, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{n} {ap}")
}

/// "4 days 6 h", "5 h 20 min", "35 min" for a number of minutes.
pub fn span_text(minutes: usize) -> String {
    let (d, h, m) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if d > 0 {
        format!("{d} day{} {h} h", if d == 1 { "" } else { "s" })
    } else if h > 0 {
        format!("{h} h {m:02} min")
    } else {
        format!("{m} min")
    }
}

/// Decimal day span for insight copy: `4.8 days` (under one day falls back to [`span_text`]).
pub fn span_days_decimal(minutes: usize) -> String {
    if minutes < 1440 {
        return span_text(minutes);
    }
    let days = minutes as f64 / 1440.0;
    let s = format!("{days:.1}");
    let trimmed = if let Some(stripped) = s.strip_suffix(".0") { format!("{stripped} days") } else { format!("{s} days") };
    trimmed
}

fn cpu_busy_label(share: f32) -> &'static str {
    if share < 5.0 {
        "rarely busy"
    } else if share < 25.0 {
        "sometimes busy"
    } else {
        "often busy"
    }
}

fn memory_level_label(avg: f32) -> &'static str {
    if avg < 60.0 {
        "usually low"
    } else if avg < 80.0 {
        "usually moderate"
    } else {
        "usually high"
    }
}

/// What the history says about one metric.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub busy: Busy,
    pub stat: Option<Stat>,
    pub hour: Option<(u8, f32)>,
}

/// Labelled insight lines for the card, most important first. Empty while there is too little history.
pub fn sentences(cpu: Reading, ram: Reading, cpu_top: Option<&Group>, ram_top: Option<&Group>, _mem_total: u64) -> Vec<String> {
    let mut out = Vec::new();
    if cpu.busy.covered >= MIN_MINUTES {
        let share = cpu.busy.share();
        let span = span_days_decimal(cpu.busy.covered);
        let label = cpu_busy_label(share);
        let mut s = if cpu.busy.over == 0 {
            format!("CPU: {label}. Above {CPU_BUSY_PCT:.0}% never over the last {span}.")
        } else if share < 2.0 {
            format!("CPU: {label}. Above {CPU_BUSY_PCT:.0}% only {share:.0}% of the time over the last {span}.")
        } else {
            format!("CPU: {label}. Above {CPU_BUSY_PCT:.0}% {share:.0}% of the time over the last {span}.")
        };
        if cpu.busy.over > 0 {
            if let Some((h, _)) = cpu.hour {
                s.push_str(&format!(" Busiest around {}.", hour_text(h)));
            }
        }
        out.push(s);
    }
    if ram.busy.covered >= MIN_MINUTES {
        if let Some(st) = ram.stat {
            let share = ram.busy.share();
            let level = memory_level_label(st.avg);
            let mut s = format!("Memory: {level}. Averages {:.0}%", st.avg);
            if ram.busy.over > 0 {
                let freq = if share >= 50.0 { "most of the time" } else { "some of the time" };
                s.push_str(&format!(" and stays above {RAM_TIGHT_PCT:.0}% {freq}"));
            }
            s.push('.');
            out.push(s);
        }
    }
    if cpu.busy.over > 0 || cpu.stat.is_some_and(|s| s.avg >= 60.0) {
        if let Some(g) = cpu_top {
            let name = if g.is_self { format!("{} (this app)", g.friendly_name) } else { g.friendly_name.clone() };
            let procs = if g.count > 1 { format!("{} processes, ", g.count) } else { String::new() };
            out.push(format!("Top CPU now: {name} ({procs}{:.0}%).", g.cpu));
        }
    }
    if ram.busy.over > 0 || ram.stat.is_some_and(|s| s.avg >= 75.0) {
        if let Some(g) = ram_top {
            let name = if g.is_self { format!("{} (this app)", g.friendly_name) } else { g.friendly_name.clone() };
            let across = if g.count > 1 { format!(" across {} processes", g.count) } else { String::new() };
            out.push(format!("Top memory now: {name}, {}{across}.", fmt_bytes(g.mem_bytes)));
        }
    }
    out
}

impl App {
    /// The Dashboard card. Does nothing until the usage history has enough minutes.
    pub(crate) fn insight_card(&mut self, ui: &mut Ui) {
        let now = crate::cmd::now_unix();
        let offset = crate::cmd::local_offset_secs();
        let h = &self.usage.hist;
        // The week shows the trend; the minutes of "today" would hide it after a restart.
        let range = Range::Week;
        let st = h.stats(now, range, offset);
        let reading = |m: Metric, level: f32| Reading {
            busy: h.busy(now, range, offset, m, level),
            stat: st.stat(m),
            hour: h.busiest_hour(now, range, offset, m),
        };
        let cpu = reading(Metric::Cpu, CPU_BUSY_PCT);
        let ram = reading(Metric::Ram, RAM_TIGHT_PCT);
        let all = groups(&self.sampler.rows, std::process::id());
        let (tc, tm) = (top_cpu(&all, TOP), top_mem(&all, TOP));
        let text = sentences(cpu, ram, tc.first(), tm.first(), self.sampler.mem_total);
        // Keep the card while CPU is still measuring so "Most CPU now" can show a placeholder.
        if text.is_empty() && tc.is_empty() && tm.is_empty() && self.sampler.cpu_ready {
            return;
        }
        let mut review: Option<u32> = None;
        let mut explain: Option<u32> = None;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                icon_badge(ui, icon::LIGHTBULB, AMBER(), 28.0);
                ui.label(h2("What is using your PC"));
            });
            for t in &text {
                ui.add(egui::Label::new(muted(t)).wrap());
            }
            let total = self.sampler.mem_total.max(1) as f64;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    ui.label(semi("Most CPU now"));
                    if !self.sampler.cpu_ready {
                        ui.label(muted("Measuring…"));
                    } else {
                        for g in &tc {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(format!("{}  {:.0}%", g.friendly_name, g.cpu)).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Explain").on_hover_text("Ask Chat what this is and whether to worry").clicked() {
                                        explain = Some(g.top_cpu_pid);
                                    }
                                    if ui
                                        .small_button("Review")
                                        .on_hover_text("Open it in Processes (ending it still asks first)")
                                        .clicked()
                                    {
                                        review = Some(g.top_cpu_pid);
                                    }
                                });
                            });
                        }
                    }
                } else if k == 1 {
                    ui.label(semi("Most memory now"));
                    for g in &tm {
                        ui.horizontal(|ui| {
                            let pct = g.mem_bytes as f64 * 100.0 / total;
                            ui.add(egui::Label::new(format!("{}  {} ({pct:.0}%)", g.friendly_name, fmt_bytes(g.mem_bytes))).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Explain").on_hover_text("Ask Chat what this is and whether to worry").clicked() {
                                    explain = Some(g.top_mem_pid);
                                }
                                if ui.small_button("Review").on_hover_text("Open it in Processes (ending it still asks first)").clicked() {
                                    review = Some(g.top_mem_pid);
                                }
                            });
                        });
                    }
                }
            });
            ui.label(caption("Review opens the Processes page with it selected; nothing is ended or changed from here."));
        });
        if let Some(pid) = review {
            self.jump_to_process(pid);
        } else if let Some(pid) = explain {
            if let Some(r) = self.sampler.rows.iter().find(|r| r.pid == pid).cloned() {
                let same = self.sampler.rows.iter().filter(|x| x.name.eq_ignore_ascii_case(&r.name)).count();
                let f = crate::explain::process(&r, same, self.sampler.mem_total);
                self.explain(f);
            }
        }
    }
}

#[cfg(test)]
mod tests;
