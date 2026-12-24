//! Average usage cards and chart (v0.9.4), shown on the Dashboard.
//! The numbers come from `usage.rs` (real measurements, minute averages kept on this PC).

#![forbid(unsafe_code)]
use eframe::egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use egui_plot::{GridMark, HoverPosition, Line, Plot, PlotPoints};

use crate::icons as icon;
use crate::theme::{self, caption, card, h2, muted, ACCENT, AMBER, BORDER, GREEN, MUTED, TEXT, VIOLET};
use crate::usage::{collecting_text, covered_text, Metric, Range, RangeStats, Stat, Store};

fn color(m: Metric) -> Color32 {
    match m {
        Metric::Cpu => ACCENT(),
        Metric::Ram => VIOLET(),
        Metric::Gpu => GREEN(),
        Metric::Vram => AMBER(),
    }
}

fn pct_text(v: f32) -> String {
    format!("{v:.0}%")
}

fn mb_text(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// (average text, peak text, bar fraction 0..1) for one metric.
fn figures(m: Metric, s: Stat, st: &RangeStats) -> (String, String, f32) {
    match m {
        Metric::Vram => {
            let total = st.vram_total_mb as f32;
            let frac = if total > 0.0 { s.avg / total } else { 0.0 };
            (mb_text(s.avg), format!("peak {}", mb_text(s.peak)), frac)
        }
        _ => (pct_text(s.avg), format!("peak {}", pct_text(s.peak)), s.avg / 100.0),
    }
}

fn bar(ui: &mut Ui, frac: f32, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), Color32::from_white_alpha(14));
    let mut f = rect;
    f.set_width(rect.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, CornerRadius::same(3), c);
}

fn range_card(ui: &mut Ui, store: &Store, now: i64, offset: i64, range: Range, metrics: &[Metric]) {
    let st = store.hist.stats(now, range, offset);
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.label(h2(range.label()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if st.ready() {
                    ui.label(caption(covered_text(st.covered)));
                }
            });
        });
        if !st.ready() {
            ui.horizontal(|ui| {
                crate::theme::spinner(ui);
                ui.label(muted(collecting_text(st.covered)));
            });
            ui.label(caption(format!("Averages appear after {} minutes of readings.", crate::usage::ENOUGH_MINUTES)));
            return;
        }
        for &m in metrics {
            match st.stat(m) {
                Some(s) => {
                    let (avg, peak, frac) = figures(m, s, &st);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(m.label()).color(MUTED()).size(13.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(caption(peak));
                            ui.label(RichText::new(avg).size(18.0).family(theme::semibold_family()).color(TEXT()));
                        });
                    });
                    bar(ui, frac, color(m));
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(m.label()).color(MUTED()).size(13.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(caption("no GPU reading on this PC"));
                        });
                    });
                }
            }
        }
    });
}

/// The three range cards and one chart. `metrics` picks what is shown (all four on the Dashboard,
/// GPU load and video memory).
pub fn usage_section(ui: &mut Ui, store: &Store, range: &mut Range, metrics: &[Metric], id: &str) {
    let now = crate::cmd::now_unix();
    let offset = crate::cmd::local_offset_secs();
    ui.horizontal(|ui| {
        theme::icon_badge(ui, icon::CHART_LINE_UP, ACCENT(), 28.0);
        ui.label(h2("Average usage"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(caption("A reading every 10 s while this app is open · minute averages kept on this PC for 7 days"));
        });
    });
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let ranges: Vec<_> = Range::ALL.into_iter().collect();
        crate::theme::responsive_columns(ui, 3, 230.0, ranges.len(), |ui, i| {
            range_card(ui, store, now, offset, ranges[i], metrics);
        });
    });
    card(ui, |ui| {
        ui.horizontal(|ui| {
            for r in Range::ALL {
                ui.selectable_value(range, r, r.label());
            }
            ui.add_space(10.0);
            for &m in metrics {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(3), color(m));
                ui.label(caption(if m == Metric::Vram { "Video memory (% of total)" } else { m.label() }));
                ui.add_space(6.0);
            }
        });
        let st = store.hist.stats(now, *range, offset);
        if !st.ready() {
            ui.add_space(6.0);
            ui.label(muted(format!("The chart appears when there is enough to draw: {}", collecting_text(st.covered))));
            return;
        }
        let pts = store.hist.series(now, *range, offset);
        let total = st.vram_total_mb.max(1) as f32;
        let r = *range;
        let to_x = move |t: i64| (t - now) as f64 / 60.0;
        Frame::new()
            .fill(theme::surface([18, 21, 27], [248, 249, 252]))
            .stroke(Stroke::new(1.0_f32, BORDER()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(6, 6))
            .show(ui, |ui| {
                Plot::new(format!("{id}_{}", r.label()))
                    .height(170.0)
                    .allow_zoom(false)
                    .allow_drag(false)
                    .allow_scroll(false)
                    .allow_boxed_zoom(false)
                    .allow_double_click_reset(false)
                    .show_axes([true, false])
                    .show_grid([false, true])
                    .show_background(false)
                    .set_margin_fraction(Vec2::new(0.0, 0.02))
                    .include_x(to_x(r.start(now, offset)))
                    .include_x(0.0)
                    .include_y(-12.0) // room for the time labels under the lines
                    .include_y(100.0)
                    .y_grid_spacer(|_| (1..4).map(|i| GridMark { value: 25.0 * f64::from(i), step_size: 25.0 }).collect())
                    .x_axis_formatter(move |mark, _| {
                        let t = now + (mark.value * 60.0) as i64;
                        match r {
                            Range::LastHour => format!("{} min ago", (-mark.value).round() as i64),
                            Range::Today => crate::cmd::local_stamp(t)[11..16].to_owned(),
                            Range::Week => crate::cmd::local_stamp(t)[5..10].to_owned(),
                        }
                    })
                    .cursor_color(if theme::is_light() { Color32::from_black_alpha(60) } else { Color32::from_white_alpha(70) })
                    .label_formatter(|pos| {
                        Some(match pos {
                            HoverPosition::NearDataPoint { plot_name, position, .. } => format!("{plot_name}  {:.0}%", position.y),
                            HoverPosition::Elsewhere { position } => format!("  {:.0}%", position.y),
                        })
                    })
                    .show(ui, |plot| {
                        for &m in metrics {
                            let mut segs: Vec<Vec<[f64; 2]>> = vec![Vec::new()];
                            for p in &pts {
                                let v = match m {
                                    Metric::Cpu => p.cpu,
                                    Metric::Ram => p.ram,
                                    Metric::Gpu => p.gpu,
                                    Metric::Vram => p.vram.map(|v| v / total * 100.0),
                                };
                                match v {
                                    Some(v) => segs.last_mut().expect("one segment").push([to_x(p.t), f64::from(v)]),
                                    None if !segs.last().is_some_and(Vec::is_empty) => segs.push(Vec::new()),
                                    None => {}
                                }
                            }
                            for (i, seg) in segs.into_iter().filter(|s| !s.is_empty()).enumerate() {
                                let pts: PlotPoints = seg.into_iter().collect();
                                let name = if i == 0 { m.label().to_owned() } else { format!("{} ", m.label()) };
                                plot.line(Line::new(name, pts).color(color(m)).width(2.0_f32).fill(0.0_f32).fill_alpha(0.08_f32));
                            }
                        }
                    });
            });
        ui.label(caption("Gaps are times when Procwell was closed. Each point is the average of its minutes."));
    });
}
