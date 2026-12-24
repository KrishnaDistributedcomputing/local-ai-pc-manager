//! "What is using your PC" (v0.9.7): the usage history and the running programs, in plain words.
//!
//! The Dashboard shows one card with a sentence such as *CPU was at 90% or more for 12% of the
//! 4 days on record, mostly around 4 PM*, and the three programs that use the most CPU and memory
//! right now, with every instance of a program added together (Edge is 39 processes). The buttons
//! only open the existing Processes page with that program selected (where ending or lowering a
//! process still asks first) or ask the AI chat to explain it. Nothing is ended from here.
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

/// All the processes with one name, added together.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Name as Windows shows it, from the largest instance.
    pub name: String,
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

/// What the history says about one metric.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub busy: Busy,
    pub stat: Option<Stat>,
    pub hour: Option<(u8, f32)>,
}

/// The sentences for the card, most important first. Empty while there is too little history.
pub fn sentences(cpu: Reading, ram: Reading, cpu_top: Option<&Group>, ram_top: Option<&Group>, mem_total: u64) -> Vec<String> {
    let mut out = Vec::new();
    if cpu.busy.covered >= MIN_MINUTES {
        let share = cpu.busy.share();
        let span = span_text(cpu.busy.covered);
        let mut s = if cpu.busy.over == 0 {
            format!("CPU never reached {CPU_BUSY_PCT:.0}% for a whole minute in the {span} on record.")
        } else if share < 2.0 {
            format!("CPU was at {CPU_BUSY_PCT:.0}% or more for only {share:.0}% of the {span} on record.")
        } else {
            format!("CPU was at {CPU_BUSY_PCT:.0}% or more for {share:.0}% of the {span} on record.")
        };
        if cpu.busy.over > 0 {
            if let Some((h, avg)) = cpu.hour.filter(|(_, a)| *a >= 60.0) {
                s.push_str(&format!(" The busiest hour is around {} ({avg:.0}% on average).", hour_text(h)));
            }
        }
        out.push(s);
    }
    if ram.busy.covered >= MIN_MINUTES {
        if let Some(st) = ram.stat {
            let share = ram.busy.share();
            let tail =
                if ram.busy.over == 0 { String::new() } else { format!(", and {RAM_TIGHT_PCT:.0}% or more for {share:.0}% of the time") };
            out.push(format!("Memory averaged {:.0}% (peak {:.0}%){tail}.", st.avg, st.peak));
        }
    }
    // The causes are what is running now, which is not always what ran earlier; say so.
    if cpu.busy.over > 0 || cpu.stat.is_some_and(|s| s.avg >= 60.0) {
        if let Some(g) = cpu_top {
            out.push(format!(
                "Right now the biggest CPU user is {}{}: {:.0}% of the CPU{}.",
                g.name,
                if g.is_self { " (this app)" } else { "" },
                g.cpu,
                if g.count > 1 { format!(", {} processes together", g.count) } else { String::new() }
            ));
        }
    }
    if ram.busy.over > 0 || ram.stat.is_some_and(|s| s.avg >= 75.0) {
        if let Some(g) = ram_top {
            let share = if mem_total > 0 {
                format!(" ({:.0}% of the memory)", g.mem_bytes as f64 * 100.0 / mem_total as f64)
            } else {
                String::new()
            };
            out.push(format!(
                "The biggest memory user is {}{}: {}{share}{}.",
                g.name,
                if g.is_self { " (this app)" } else { "" },
                fmt_bytes(g.mem_bytes),
                if g.count > 1 { format!(" in {} processes", g.count) } else { String::new() }
            ));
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
        if text.is_empty() && tc.is_empty() {
            return;
        }
        let mut review: Option<u32> = None;
        let mut explain: Option<u32> = None;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                icon_badge(ui, icon::LIGHTBULB, AMBER(), 28.0);
                ui.label(h2("What is using your PC"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption("All copies of a program added together"));
                });
            });
            for t in &text {
                ui.add(egui::Label::new(muted(t)).wrap());
            }
            let total = self.sampler.mem_total.max(1) as f64;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    ui.label(semi("Most CPU now"));
                    for g in &tc {
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(format!("{}  {:.0}%", g.name, g.cpu)).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Explain").on_hover_text("Ask the AI chat what this is and whether to worry").clicked() {
                                    explain = Some(g.top_cpu_pid);
                                }
                                if ui.small_button("Review").on_hover_text("Open it in Processes (ending it still asks first)").clicked() {
                                    review = Some(g.top_cpu_pid);
                                }
                            });
                        });
                    }
                } else if k == 1 {
                    ui.label(semi("Most memory now"));
                    for g in &tm {
                        ui.horizontal(|ui| {
                            let pct = g.mem_bytes as f64 * 100.0 / total;
                            ui.add(egui::Label::new(format!("{}  {} ({pct:.0}%)", g.name, fmt_bytes(g.mem_bytes))).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Explain").on_hover_text("Ask the AI chat what this is and whether to worry").clicked() {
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
