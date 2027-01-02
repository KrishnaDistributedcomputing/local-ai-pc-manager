//! The Battery page and the Dashboard battery tile (v0.9.8).
//!
//! Live numbers come from `battery_sys.rs` (its own thread); the 24 h / 7 day chart and the
//! averages come from the usage history; the sentences come from `battery.rs`. The page only reads.
//! The one thing it can do is open Windows' own battery saver or power mode settings, after a click
//! on Open in a confirm line; it never changes a power setting itself.

#![forbid(unsafe_code)]
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use egui_plot::{GridMark, HoverPosition, Line, Plot, PlotPoints};

use crate::battery::{self, Insight, Level, Reading, SettingsPage, State, Stats, Verdict};
use crate::icons as icon;
use crate::theme::{
    self, caption, card, gauge, h2, ink, muted, notice, page_header, pill, ACCENT, AMBER, BORDER, GREEN, MUTED, RED, TEAL, TEXT,
};
use crate::usage::Minute;
use crate::{App, Tab};

const CACHE_FOR: Duration = Duration::from_secs(5);
const DAY: i64 = 24 * 3600;

/// Page state: which chart range, the open confirm line, and the computed figures (refreshed every 5 s).
#[derive(Default)]
pub struct BatteryUi {
    pub week: bool,
    pub confirm: Option<SettingsPage>,
    pub note: String,
    cache: Option<Cache>,
}

struct Cache {
    at: Instant,
    week: bool,
    stats: Stats,
    points: Vec<battery::Point>,
    insights: Vec<Insight>,
    now: i64,
}

pub fn icon_for(percent: f32, charging: bool) -> &'static str {
    if charging {
        icon::BATTERY_CHARGING
    } else if percent <= 10.0 {
        icon::BATTERY_WARNING
    } else if percent <= 20.0 {
        icon::BATTERY_EMPTY
    } else if percent <= 40.0 {
        icon::BATTERY_LOW
    } else if percent <= 65.0 {
        icon::BATTERY_MEDIUM
    } else if percent <= 90.0 {
        icon::BATTERY_HIGH
    } else {
        icon::BATTERY_FULL
    }
}

fn charge_color(r: &Reading) -> Color32 {
    if r.state == State::Charging {
        TEAL()
    } else if r.percent <= battery::LOW_PCT && r.discharging() {
        RED()
    } else if r.percent <= 30.0 && r.discharging() {
        AMBER()
    } else {
        GREEN()
    }
}

fn verdict_color(v: Verdict) -> Color32 {
    match v {
        Verdict::Good => GREEN(),
        Verdict::Fair => AMBER(),
        Verdict::Worn => RED(),
    }
}

fn wh_text(wh: Option<f32>) -> String {
    wh.map_or_else(|| "not reported".to_owned(), |v| format!("{v:.1} Wh ({:.0} mWh)", v * 1000.0))
}

impl App {
    /// Programs using the most CPU now, as (name, percent): the "who might be draining it" clue.
    fn battery_top_cpu(&self) -> Vec<(String, f32)> {
        let all = crate::insight::groups(&self.sampler.rows, std::process::id());
        crate::insight::top_cpu(&all, 3).into_iter().map(|g| (g.name, g.cpu)).collect()
    }

    /// Battery figures for the self-healing round (None: no battery or not read yet).
    pub(crate) fn battery_obs(&self) -> Option<battery::Obs> {
        let snap = self.battery.snapshot();
        let r = snap.fresh()?;
        let now = crate::cmd::now_unix();
        let mins = self.usage.hist.minutes_since(now - 7 * DAY, now);
        let st = battery::stats(&mins, r.full_wh);
        Some(battery::Obs {
            percent: r.percent,
            discharging: r.discharging(),
            health_pct: r.health_pct,
            cycles: r.cycles,
            recent_w: battery::recent_drain_w(&mins, now),
            typical_w: st.avg_drain_w,
            top_cpu: self.battery_top_cpu().into_iter().next(),
        })
    }

    fn refresh_battery_cache(&mut self, r: &Reading) {
        let week = self.battery_ui.week;
        let fresh = self.battery_ui.cache.as_ref().is_some_and(|c| c.week == week && c.at.elapsed() < CACHE_FOR);
        if fresh {
            return;
        }
        let now = crate::cmd::now_unix();
        let from = now - if week { 7 * DAY } else { DAY };
        let mins: Vec<Minute> = self.usage.hist.minutes_since(from, now);
        let stats = battery::stats(&mins, r.full_wh);
        let bucket = if week { 1800 } else { 300 };
        let points = battery::series(&mins, from, now, bucket);
        let insights = battery::insights(r, &stats, &self.battery_top_cpu());
        self.battery_ui.cache = Some(Cache { at: Instant::now(), week, stats, points, insights, now });
    }

    /// (charge percent, charging, badge) for the sidebar entry; a badge only when the charge is low.
    pub(crate) fn battery_nav(&self) -> (f32, bool, Option<(String, Color32)>) {
        match self.battery.snapshot().reading {
            Some(r) => {
                let low = r.discharging() && r.percent <= 20.0;
                (
                    r.percent,
                    r.state == State::Charging,
                    low.then(|| (format!("{:.0}%", r.percent), if r.percent <= battery::LOW_PCT { RED() } else { AMBER() })),
                )
            }
            None => (100.0, false, None),
        }
    }

    // ------------------------------------------------------------------ Battery page

    pub(crate) fn battery_ui(&mut self, ui: &mut Ui) {
        self.battery.want(Duration::from_secs(8));
        ui.spacing_mut().item_spacing.y = 16.0;
        let snap = self.battery.snapshot();
        let Some(r) = snap.reading.clone() else {
            page_header(ui, icon::BATTERY_FULL, "Battery", "Charge, health and how long it lasts", |_| {});
            if !snap.checked {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::spinner(ui);
                        ui.label(muted("Reading the battery…"));
                    });
                });
            } else {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::icon_badge(ui, icon::BATTERY_EMPTY, MUTED(), 40.0);
                        ui.vertical(|ui| {
                            ui.label(h2("No battery detected"));
                            ui.label(muted("This PC does not report a battery, which is normal for a desktop. There is nothing to monitor here, and the Dashboard shows no battery tile."));
                            ui.label(caption("On a laptop, this page fills in as soon as Windows reports a battery. The check repeats every few minutes."));
                        });
                    });
                });
            }
            return;
        };
        self.refresh_battery_cache(&r);

        let sub = [r.name.as_str(), r.chemistry.as_str(), r.manufacturer.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ·  ");
        page_header(
            ui,
            icon_for(r.percent, r.state == State::Charging),
            "Battery",
            if sub.is_empty() { "Charge, health and how long it lasts" } else { &sub },
            |_| {},
        );

        // Now
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let col = charge_color(&r);
                gauge(ui, "batt_gauge", r.percent / 100.0, col, &format!("{:.0}%", r.percent), r.state.short(), 112.0);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(h2(r.state.label()));
                        let power = match r.on_ac {
                            Some(true) => Some(("On AC power", ACCENT())),
                            Some(false) => Some(("On battery power", AMBER())),
                            None => None,
                        };
                        if let Some((t, c)) = power {
                            pill(ui, None, t, c);
                        }
                        if r.critical {
                            pill(ui, Some(icon::WARNING), "Critical", RED());
                        }
                    });
                    ui.label(ink(r.rate_text()));
                    let t = r.time_text();
                    if !t.is_empty() {
                        ui.label(RichText::new(t).size(18.0).family(theme::semibold_family()).color(TEXT()));
                    }
                    let mut bits = Vec::new();
                    if let (Some(a), Some(b)) = (r.remaining_wh, r.full_wh) {
                        bits.push(format!("{a:.1} of {b:.1} Wh in the battery"));
                    }
                    if let Some(v) = r.voltage_v {
                        bits.push(format!("{v:.2} V"));
                    }
                    if !bits.is_empty() {
                        ui.label(caption(bits.join("  ·  ")));
                    }
                    if let Some(n) = &snap.note {
                        ui.label(caption(n.clone()));
                    }
                });
            });
        });

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            crate::theme::responsive_columns(ui, 2, 340.0, 2, |ui, k| {
                if k == 0 {
                    self.battery_health_card(ui, &r);
                } else if k == 1 {
                    self.battery_power_card(ui, &r);
                }
            });
        });

        self.battery_history_card(ui);
        self.battery_insights_card(ui);
    }

    fn battery_health_card(&mut self, ui: &mut Ui, r: &Reading) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::HEARTBEAT, GREEN(), 28.0);
                ui.label(h2("Health"));
                if let Some(h) = r.health_pct {
                    let v = Verdict::of(h);
                    pill(ui, None, v.label(), verdict_color(v));
                }
            });
            match (r.health_pct, r.wear_pct) {
                (Some(h), Some(w)) => {
                    let v = Verdict::of(h);
                    theme::hbar(ui, "Health", h / 100.0, &format!("{h:.0}%"), verdict_color(v));
                    theme::hbar(ui, "Wear", w / 100.0, &format!("{w:.0}%"), MUTED());
                }
                _ => {
                    ui.label(muted("Health needs both capacities, and this PC does not report them."));
                }
            }
            let rows = vec![
                ("Design capacity".to_owned(), wh_text(r.design_wh)),
                ("Full-charge capacity".to_owned(), wh_text(r.full_wh)),
                ("Charge cycles".to_owned(), r.cycles.map_or_else(|| "not reported".to_owned(), |c| c.to_string())),
                ("Chemistry".to_owned(), if r.chemistry.is_empty() { "not reported".to_owned() } else { r.chemistry.clone() }),
                ("Maker".to_owned(), if r.manufacturer.is_empty() { "not reported".to_owned() } else { r.manufacturer.clone() }),
            ];
            theme::kv_grid(ui, "batt_health", &rows);
            ui.label(caption("Health is what the battery holds when full compared with when it was new."));
        });
    }

    fn battery_power_card(&mut self, ui: &mut Ui, r: &Reading) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::GEAR_SIX, ACCENT(), 28.0);
                ui.label(h2("Power settings"));
            });
            let rows = vec![
                ("Battery saver".to_owned(), if r.saver { "On".to_owned() } else { "Off".to_owned() }),
                ("Power mode".to_owned(), r.power_mode.label().to_owned()),
            ];
            theme::kv_grid(ui, "batt_power", &rows);
            ui.horizontal_wrapped(|ui| {
                for p in [SettingsPage::BatterySaver, SettingsPage::PowerMode] {
                    if ui.button(format!("{}  {}", p.label(), icon::ARROW_SQUARE_OUT)).clicked() {
                        self.battery_ui.confirm = Some(p);
                    }
                }
            });
            if let Some(p) = self.battery_ui.confirm {
                notice(ui, AMBER(), |ui| {
                    ui.label(ink(format!("Open Windows Settings: {}?", p.label())));
                    ui.label(caption("This only opens the Windows page. This app never changes a power setting."));
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() {
                            self.battery_ui.note = match crate::cmd::open_uri(p.uri()) {
                                Ok(()) => format!("Opened {}", p.label()),
                                Err(e) => e,
                            };
                            self.battery_ui.confirm = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.battery_ui.confirm = None;
                        }
                    });
                });
            }
            if !self.battery_ui.note.is_empty() {
                ui.label(caption(self.battery_ui.note.clone()));
            }
            ui.label(caption("Windows decides the power mode from its Settings; the mode shown is read from the registry."));
        });
    }

    fn battery_history_card(&mut self, ui: &mut Ui) {
        let Some(c) = self.battery_ui.cache.as_ref() else { return };
        let (now, week, st, points) = (c.now, c.week, c.stats.clone(), c.points.clone());
        let st = &st;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::CHART_LINE_UP, ACCENT(), 28.0);
                ui.label(h2("Charge history"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption("A reading every 10 s while this app is open · minute averages kept for 7 days"));
                });
            });
            ui.horizontal(|ui| {
                let mut w = week;
                ui.selectable_value(&mut w, false, "Last 24 hours");
                ui.selectable_value(&mut w, true, "Last 7 days");
                if w != week {
                    self.battery_ui.week = w;
                    self.battery_ui.cache = None;
                }
                ui.add_space(8.0);
                ui.label(caption("Blue strip at the bottom: plugged in"));
            });
            if st.covered < crate::usage::ENOUGH_MINUTES {
                ui.horizontal(|ui| {
                    theme::spinner(ui);
                    ui.label(muted(crate::usage::collecting_text(st.covered)));
                });
                ui.label(caption(format!("The chart appears after {} minutes of readings.", crate::usage::ENOUGH_MINUTES)));
                return;
            }
            battery_chart(ui, &points, now, week);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                crate::theme::responsive_columns(ui, 4, 190.0, 4, |ui, k| {
                    let avg = st.avg_drain_w.map_or_else(|| "collecting…".to_owned(), |w| format!("{w:.1} W"));
                    let sub = st.drain_pct_per_hour.map_or(String::new(), |p| format!("about {p:.0}% an hour"));
                    let run = st.typical_runtime_h.map_or_else(|| "collecting…".to_owned(), battery::fmt_hours);
                    if k == 0 {
                        theme::stat_tile(ui, icon::LIGHTNING, AMBER(), "Average drain on battery", &avg, &sub);
                    } else if k == 1 {
                        theme::stat_tile(ui, icon::CLOCK, ACCENT(), "Typical runtime", &run, "full charge · estimate");
                    } else if k == 2 {
                        theme::stat_tile(
                            ui,
                            icon::BATTERY_CHARGING,
                            TEAL(),
                            "Charging sessions",
                            &st.charge_sessions.to_string(),
                            if week { "in the last 7 days" } else { "in the last 24 hours" },
                        );
                    } else if k == 3 {
                        theme::stat_tile(
                            ui,
                            icon::BATTERY_MEDIUM,
                            GREEN(),
                            "Time on battery",
                            &battery::fmt_hm(st.on_battery_min as u64 * 60),
                            &format!("plugged in {}", battery::fmt_hm(st.on_ac_min as u64 * 60)),
                        );
                    }
                });
            });
        });
    }

    fn battery_insights_card(&mut self, ui: &mut Ui) {
        let Some(c) = self.battery_ui.cache.as_ref() else { return };
        let items = c.insights.clone();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon::LIGHTBULB, AMBER(), 28.0);
                ui.label(h2("What this means"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption("Measured values are exact; \"estimate\" lines are not"));
                });
            });
            if items.is_empty() {
                ui.label(muted("Nothing to report yet."));
            }
            for it in items {
                let (ic, col) = match it.level {
                    Level::Good => (icon::CHECK_CIRCLE, GREEN()),
                    Level::Warn => (icon::WARNING, AMBER()),
                    Level::Info => (icon::LIGHTBULB, ACCENT()),
                };
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(ic).color(col).size(theme::SECTION));
                    ui.add(egui::Label::new(ink(it.text)).wrap());
                });
            }
        });
    }

    // ------------------------------------------------------------------ Dashboard tile

    /// A slim battery card on the Dashboard; nothing at all on a PC without a battery.
    pub(crate) fn battery_tile(&mut self, ui: &mut Ui) {
        self.battery.want(Duration::from_secs(8));
        let snap = self.battery.snapshot();
        let Some(r) = snap.reading else { return };
        let mut open = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon_badge(ui, icon_for(r.percent, r.state == State::Charging), charge_color(&r), 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.label(h2("Battery"));
                        pill(ui, None, &format!("{:.0}%", r.percent), charge_color(&r));
                        pill(ui, None, r.state.label(), if r.on_ac == Some(true) { ACCENT() } else { AMBER() });
                    });
                    let mut bits = Vec::new();
                    let t = r.time_text();
                    if !t.is_empty() {
                        bits.push(t);
                    }
                    if r.watts > 0.0 {
                        bits.push(r.rate_text());
                    }
                    if let Some(h) = r.health_pct {
                        if let Some(c) = r.cycles {
                            bits.push(format!("Health {h:.0}% · {c} charge cycles"));
                        } else {
                            bits.push(format!("Health {h:.0}%"));
                        }
                    } else if let Some(c) = r.cycles {
                        bits.push(format!("{c} charge cycles"));
                    }
                    ui.label(caption(bits.join("  ·  ")));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(format!("Battery details  {}", icon::ARROW_RIGHT)).clicked() {
                        open = true;
                    }
                    let w = (ui.available_width() - 16.0).clamp(60.0, 260.0);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::TRACK());
                    let mut f = rect;
                    f.set_width(rect.width() * (r.percent / 100.0).clamp(0.0, 1.0));
                    ui.painter().rect_filled(f, CornerRadius::same(4), charge_color(&r));
                });
            });
        });
        if open {
            self.tab = Tab::Battery;
        }
    }
}

/// Charge over time; hours on the x axis, 0 at "now".
fn battery_chart(ui: &mut Ui, pts: &[battery::Point], now: i64, week: bool) {
    let span = if week { 7 * DAY } else { DAY };
    let gap = if week { 5400 } else { 900 };
    let to_x = move |t: i64| (t - now) as f64 / 3600.0;
    let mut segs: Vec<Vec<[f64; 2]>> = vec![Vec::new()];
    let mut ac: Vec<Vec<[f64; 2]>> = vec![Vec::new()];
    let mut last: Option<i64> = None;
    for p in pts {
        if last.is_some_and(|l| p.t - l > gap) {
            segs.push(Vec::new());
            ac.push(Vec::new());
        }
        segs.last_mut().expect("one segment").push([to_x(p.t), f64::from(p.pct)]);
        let a = ac.last_mut().expect("one segment");
        if p.on_ac {
            a.push([to_x(p.t), -6.0]);
        } else if !a.is_empty() {
            ac.push(Vec::new());
        }
        last = Some(p.t);
    }
    Frame::new()
        .fill(theme::surface([18, 21, 27], [248, 249, 252]))
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            Plot::new(if week { "batt_chart_week" } else { "batt_chart_day" })
                .height(190.0)
                .allow_zoom(false)
                .allow_drag(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .allow_double_click_reset(false)
                .show_axes([true, false])
                .show_grid([false, true])
                .show_background(false)
                .set_margin_fraction(Vec2::new(0.0, 0.02))
                .include_x(to_x(now - span))
                .include_x(0.0)
                .include_y(-12.0)
                .include_y(100.0)
                .y_grid_spacer(|_| (1..4).map(|i| GridMark { value: 25.0 * f64::from(i), step_size: 25.0 }).collect())
                .x_axis_formatter(move |mark, _| {
                    let t = now + (mark.value * 3600.0) as i64;
                    if week {
                        crate::cmd::local_stamp(t)[5..10].to_owned()
                    } else {
                        crate::cmd::local_stamp(t)[11..16].to_owned()
                    }
                })
                .cursor_color(theme::MUTED().gamma_multiply(0.55))
                .label_formatter(|pos| match pos {
                    HoverPosition::NearDataPoint { position, .. } | HoverPosition::Elsewhere { position } => {
                        Some(format!("  {:.0}%", position.y))
                    }
                })
                .show(ui, |plot| {
                    for (i, seg) in ac.into_iter().filter(|s| s.len() > 1).enumerate() {
                        let pts: PlotPoints = seg.into_iter().collect();
                        plot.line(Line::new(format!("Plugged in {i}"), pts).color(ACCENT()).width(4.0_f32));
                    }
                    for (i, seg) in segs.into_iter().filter(|s| !s.is_empty()).enumerate() {
                        let pts: PlotPoints = seg.into_iter().collect();
                        let name = if i == 0 { "Charge".to_owned() } else { format!("Charge {i}") };
                        plot.line(Line::new(name, pts).color(GREEN()).width(2.0_f32).fill(0.0_f32).fill_alpha(0.08_f32));
                    }
                });
        });
    ui.label(caption("Gaps are times when Procwell was closed. Each point is the average of its minutes."));
}
