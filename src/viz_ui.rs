//! Drawing for the v0.14.0 graphics, all with the egui painter: process bubble map, treemap,
//! CPU core heatmap and small animated history charts. Colours come from the theme palette so
//! Light (the default) and Dark both look right. Animations only repaint while something is
//! moving, so they cost almost nothing when the values are steady.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect as ERect, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::{self, caption, lerp_color, ACCENT, AMBER, BORDER, CARD, GREEN, MUTED, RED, TEXT, TRACK};
use crate::viz::{self, Rect};

fn er(r: Rect) -> ERect {
    ERect::from_min_size(Pos2::new(r.x, r.y), Vec2::new(r.w.max(0.0), r.h.max(0.0)))
}

/// Shortens `text` with an ellipsis so it fits `max_w`; None when not even 3 characters fit.
pub fn fit_text(p: &egui::Painter, text: &str, font: &FontId, max_w: f32, color: Color32) -> Option<String> {
    if max_w <= 8.0 {
        return None;
    }
    if p.layout_no_wrap(text.to_owned(), font.clone(), color).size().x <= max_w {
        return Some(text.to_owned());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut k = chars.len();
    while k > 0 {
        k -= 1;
        let cand: String = chars[..k].iter().collect::<String>().trim_end().to_owned() + "…";
        if p.layout_no_wrap(cand.clone(), font.clone(), color).size().x <= max_w {
            return if k >= 2 { Some(cand) } else { None };
        }
    }
    None
}

fn rr(r: ERect) -> Rect {
    Rect::new(r.min.x, r.min.y, r.width(), r.height())
}

/// Eases a stored value towards `target`. Keeps repainting only while it is still moving.
pub fn animated(ui: &Ui, key: egui::Id, target: f32) -> f32 {
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let cur = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(target);
    let next = viz::ease(cur, target, dt, 0.12);
    if next != cur {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(key, next));
    next
}

/// Green (idle) to amber to red (busy), readable on both themes.
pub fn heat_color(frac: f32) -> Color32 {
    // Neutral/blue at normal load, amber from 75%, red from 90%.
    let f = frac.clamp(0.0, 1.0);
    let (low, normal, warn, hot) = if theme::is_light() {
        (
            Color32::from_rgb(226, 237, 250),
            Color32::from_rgb(150, 190, 235),
            Color32::from_rgb(245, 190, 80),
            Color32::from_rgb(226, 84, 76),
        )
    } else {
        (Color32::from_rgb(28, 44, 68), Color32::from_rgb(40, 84, 140), Color32::from_rgb(176, 132, 36), Color32::from_rgb(214, 70, 66))
    };
    if f < 0.70 {
        lerp_color(low, normal, f / 0.70)
    } else if f < 0.80 {
        lerp_color(normal, warn, (f - 0.70) / 0.10)
    } else if f < 0.90 {
        warn
    } else {
        lerp_color(warn, hot, (f - 0.90) / 0.10)
    }
}

/// Text colour that stays readable on a heat tile.
fn heat_text(frac: f32) -> Color32 {
    if theme::is_light() {
        if frac > 0.92 {
            Color32::WHITE
        } else {
            Color32::from_rgb(24, 28, 36)
        }
    } else {
        Color32::from_rgb(236, 238, 244)
    }
}

// ---------------------------------------------------------------------------------------------
// CPU core heatmap
// ---------------------------------------------------------------------------------------------

/// One tile per logical core, coloured by its current load.
pub fn core_heatmap(ui: &mut Ui, id: &str, cores: &[f32]) {
    if cores.is_empty() {
        ui.label(caption("No per-core data yet."));
        return;
    }
    let gap = 6.0;
    let avail = ui.available_width();
    let want = if cores.len() > 32 { 44.0 } else { 60.0 };
    let cols = (((avail + gap) / (want + gap)).floor() as usize).clamp(1, cores.len());
    let tile = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(24.0);
    let h = (tile * 0.72).clamp(30.0, 56.0);
    let rows = cores.len().div_ceil(cols);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, rows as f32 * (h + gap) - gap), Sense::hover());
    for (i, &usage) in cores.iter().enumerate() {
        let target = (usage.clamp(0.0, 100.0) / 5.0).round() * 5.0;
        let v = animated(ui, egui::Id::unique((id, "core", i)), target);
        let (c, r) = (i % cols, i / cols);
        let t =
            ERect::from_min_size(Pos2::new(rect.min.x + c as f32 * (tile + gap), rect.min.y + r as f32 * (h + gap)), Vec2::new(tile, h));
        let resp = ui.interact(t, egui::Id::unique((id, "core_tile", i)), Sense::hover());
        let p = ui.painter();
        p.rect_filled(t, CornerRadius::same(8), heat_color(v / 100.0));
        p.rect_stroke(t, CornerRadius::same(8), Stroke::new(1.0_f32, BORDER()), StrokeKind::Inside);
        let tc = heat_text(v / 100.0);
        if h >= 40.0 && tile >= 44.0 {
            p.text(
                t.center() - Vec2::new(0.0, 7.0),
                Align2::CENTER_CENTER,
                format!("{i}"),
                FontId::proportional(10.5),
                tc.gamma_multiply(0.75),
            );
            p.text(
                t.center() + Vec2::new(0.0, 7.0),
                Align2::CENTER_CENTER,
                format!("{usage:.0}%"),
                FontId::new(13.0, theme::semibold_family()),
                tc,
            );
        } else {
            p.text(t.center(), Align2::CENTER_CENTER, format!("{usage:.0}"), FontId::new(11.5, theme::semibold_family()), tc);
        }
        resp.on_hover_text(format!("Logical core {i}: {usage:.0}% busy"));
    }
    ui.add_space(6.0);
    legend_scale(ui, "idle", "busy");
}

fn legend_scale(ui: &mut Ui, left: &str, right: &str) {
    ui.horizontal(|ui| {
        ui.label(caption(left));
        let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 8.0), Sense::hover());
        let n = 24;
        for i in 0..n {
            let x0 = r.min.x + r.width() * i as f32 / n as f32;
            let x1 = r.min.x + r.width() * (i + 1) as f32 / n as f32;
            ui.painter().rect_filled(
                ERect::from_min_max(Pos2::new(x0, r.min.y), Pos2::new(x1 + 0.5, r.max.y)),
                CornerRadius::ZERO,
                heat_color(i as f32 / (n - 1) as f32),
            );
        }
        ui.label(caption(right));
    });
}

// ---------------------------------------------------------------------------------------------
// Process bubble map
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Bubble {
    pub pid: u32,
    pub name: String,
    pub mem: u64,
    pub cpu: f32,
}

#[derive(Default, Clone)]
struct BubbleState {
    pos: HashMap<u32, (f32, f32, f32)>,
}

/// Bubble size = memory, colour = CPU. Returns the PID of a clicked bubble.
pub fn bubble_map(ui: &mut Ui, id: &str, bubbles: &[Bubble], height: f32, selected: Option<u32>) -> Option<u32> {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(12), theme::surface([18, 21, 27], [248, 249, 252]));
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0_f32, BORDER()), StrokeKind::Inside);
    if bubbles.is_empty() {
        p.text(rect.center(), Align2::CENTER_CENTER, "Waiting for process data…", FontId::proportional(14.0), MUTED());
        return None;
    }
    let max_mem = bubbles.iter().map(|b| b.mem).max().unwrap_or(1).max(1) as f64;
    let radii: Vec<f32> = bubbles.iter().map(|b| (14.0 + 70.0 * ((b.mem as f64 / max_mem).sqrt() as f32)).max(14.0)).collect();
    // Packing is the expensive part; reuse it while the radii and the area are unchanged.
    let pkey = egui::Id::unique((id, "bubble_pack"));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    {
        use std::hash::Hash;
        for r in &radii {
            // Whole pixels: tiny memory changes do not repack the bubbles.
            (r.round() as i32).hash(&mut h);
        }
        ((rect.width() * 2.0) as i32).hash(&mut h);
        ((rect.height() * 2.0) as i32).hash(&mut h);
    }
    let phash = {
        use std::hash::Hasher;
        h.finish()
    };
    let fit: Vec<viz::Circle> = match ui.data(|d| d.get_temp::<(u64, Vec<viz::Circle>)>(pkey)) {
        Some((k, f)) if k == phash && f.len() == radii.len() => f,
        _ => {
            let packed = viz::pack_circles(&radii, 4.0);
            let (f, _) = viz::fit_circles(&packed, rr(rect), 14.0);
            ui.data_mut(|d| d.insert_temp(pkey, (phash, f.clone())));
            f
        }
    };
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let sid = egui::Id::unique((id, "bubbles"));
    let mut state: BubbleState = ui.data(|d| d.get_temp(sid)).unwrap_or_default();
    let mut moving = false;
    let mut clicked = None;
    let mut alive = HashMap::new();
    let mut order: Vec<usize> = (0..fit.len()).collect();
    // Draw large bubbles first so small ones stay visible and clickable on top.
    order.sort_by(|&a, &b| fit[b].r.total_cmp(&fit[a].r));
    // Hit test from the smallest bubble first.
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let mut hovered: Option<usize> = None;
    for &i in order.iter().rev() {
        if let Some(pt) = pointer {
            let c = fit[i];
            if rect.contains(pt) && (pt - Pos2::new(c.x, c.y)).length() <= c.r {
                hovered = Some(i);
                break;
            }
        }
    }
    for &i in &order {
        let b = &bubbles[i];
        let target = fit[i];
        let entry = state.pos.entry(b.pid).or_insert((target.x, target.y, 0.0));
        let nx = viz::ease(entry.0, target.x, dt, 0.18);
        let ny = viz::ease(entry.1, target.y, dt, 0.18);
        let nr = viz::ease(entry.2, target.r, dt, 0.18);
        if nx != entry.0 || ny != entry.1 || nr != entry.2 {
            moving = true;
        }
        *entry = (nx, ny, nr);
        alive.insert(b.pid, *entry);
        let (x, y, r) = *entry;
        if r < 1.0 {
            continue;
        }
        let frac = (b.cpu / 60.0).clamp(0.0, 1.0);
        let base = if b.cpu < 1.0 { ACCENT() } else { heat_color(frac) };
        let fill = if theme::is_light() { lerp_color(base, Color32::WHITE, 0.35) } else { lerp_color(base, Color32::BLACK, 0.25) };
        let centre = Pos2::new(x, y);
        let is_hover = hovered == Some(i);
        p.circle_filled(centre + Vec2::new(0.0, 1.5), r, Color32::from_black_alpha(if theme::is_light() { 14 } else { 50 }));
        p.circle_filled(centre, r, fill);
        let ring = if selected == Some(b.pid) {
            Stroke::new(3.0_f32, ACCENT())
        } else if is_hover {
            Stroke::new(2.0_f32, TEXT())
        } else {
            Stroke::new(1.0_f32, base)
        };
        p.circle_stroke(centre, r, ring);
        if r >= 22.0 {
            let tc0 = if theme::is_light() { Color32::from_rgb(20, 24, 32) } else { Color32::WHITE };
            let font = FontId::new((r * 0.3).clamp(10.0, 14.0), theme::semibold_family());
            // Usable width inside the circle at the label's height; never draw text past the edge.
            let max_w = r * 1.7;
            let full_w = p.layout_no_wrap(b.name.clone(), font.clone(), tc0).size().x;
            let name: String = if full_w > max_w {
                let n = b.name.chars().count();
                let mut k = ((n as f32 * max_w / full_w) as usize).min(n);
                loop {
                    let cand: String = b.name.chars().take(k).collect::<String>() + "…";
                    if k == 0 || p.layout_no_wrap(cand.clone(), font.clone(), tc0).size().x <= max_w {
                        break cand;
                    }
                    k -= 1;
                }
            } else {
                b.name.clone()
            };
            // Too small to show even a few letters: leave the bubble plain (hover shows the name).
            let show_name = r >= 26.0 && name.chars().count() >= 3;
            let tc = tc0;
            if show_name {
                p.text(centre - Vec2::new(0.0, if r >= 32.0 { 6.0 } else { 0.0 }), Align2::CENTER_CENTER, name, font, tc);
            }
            if r >= 32.0 {
                p.text(
                    centre + Vec2::new(0.0, 9.0),
                    Align2::CENTER_CENTER,
                    crate::procs::fmt_bytes(b.mem),
                    FontId::proportional(11.0),
                    tc.gamma_multiply(0.85),
                );
            }
        }
    }
    state.pos = alive;
    ui.data_mut(|d| d.insert_temp(sid, state));
    if moving {
        ui.ctx().request_repaint();
    }
    let resp = ui.interact(rect, egui::Id::unique((id, "bubble_area")), Sense::click());
    if let Some(i) = hovered {
        let b = &bubbles[i];
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        resp.clone().on_hover_ui(|ui| {
            ui.label(theme::semi(&b.name));
            ui.label(format!("PID {}", b.pid));
            ui.label(format!("Memory {}", crate::procs::fmt_bytes(b.mem)));
            ui.label(format!("CPU {}", crate::procs::fmt_percent(b.cpu)));
            ui.label(caption("Click to open the process details"));
        });
        if resp.clicked() {
            clicked = Some(b.pid);
        }
    }
    clicked
}

pub fn bubble_legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.label(caption("Bubble size = memory"));
        ui.add_space(10.0);
        ui.label(caption("Colour = CPU:"));
        legend_scale(ui, "low", "high");
    });
}

// ---------------------------------------------------------------------------------------------
// Treemap
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Tile {
    pub label: String,
    pub value: f64,
    pub value_text: String,
    /// Index of this tile in the caller's list.
    pub index: usize,
    /// True when clicking it opens its contents.
    pub can_open: bool,
    pub color: Color32,
}

pub enum TileClick {
    None,
    /// Open the contents of this tile.
    Open(usize),
    /// Select this tile.
    Select(usize),
}

/// Draws tiles sized by value. `zoom` (0..1) animates a drill-in.
pub fn treemap(ui: &mut Ui, id: &str, tiles: &[Tile], height: f32) -> TileClick {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(12), theme::surface([18, 21, 27], [248, 249, 252]));
    if tiles.is_empty() {
        p.text(rect.center(), Align2::CENTER_CENTER, "Nothing to show here.", FontId::proportional(14.0), MUTED());
        return TileClick::None;
    }
    let mut order: Vec<usize> = (0..tiles.len()).collect();
    order.sort_by(|&a, &b| tiles[b].value.total_cmp(&tiles[a].value));
    let values: Vec<f64> = order.iter().map(|&i| tiles[i].value.max(0.0)).collect();
    let rects = viz::treemap(&values, rr(rect.shrink(3.0)));
    let zoom_key = egui::Id::unique((id, "zoom"));
    let zoom = ui.data(|d| d.get_temp::<f32>(zoom_key)).unwrap_or(1.0);
    let zoom = if zoom < 1.0 {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let z = viz::ease(zoom, 1.0, dt, 0.07);
        ui.data_mut(|d| d.insert_temp(zoom_key, z));
        if z < 1.0 {
            ui.ctx().request_repaint();
        }
        z
    } else {
        1.0
    };
    let scale = 0.94 + 0.06 * zoom;
    let fade = zoom;
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let mut click = TileClick::None;
    let resp = ui.interact(rect, egui::Id::unique((id, "treemap")), Sense::click());
    for (k, &i) in order.iter().enumerate() {
        let t = &tiles[i];
        let mut r = er(rects[k]).shrink(2.0);
        if r.width() < 1.0 || r.height() < 1.0 {
            continue;
        }
        if scale < 1.0 {
            let c = rect.center() + (r.center() - rect.center()) * scale;
            r = ERect::from_center_size(c, r.size() * scale);
        }
        let hovered = pointer.is_some_and(|pt| r.contains(pt) && rect.contains(pt));
        let base = t.color;
        let fill = if theme::is_light() { lerp_color(base, Color32::WHITE, 0.55) } else { lerp_color(base, Color32::BLACK, 0.45) };
        let fill = if hovered { lerp_color(fill, base, 0.25) } else { fill };
        p.rect_filled(r, CornerRadius::same(6), fill.gamma_multiply(fade));
        p.rect_stroke(
            r,
            CornerRadius::same(6),
            Stroke::new(if hovered { 2.0_f32 } else { 1.0_f32 }, if hovered { base } else { CARD() }),
            StrokeKind::Inside,
        );
        let tc = TEXT().gamma_multiply(fade);
        let tp = p.with_clip_rect(r.intersect(p.clip_rect()));
        if r.width() > 40.0 && r.height() > 20.0 {
            let max_w = r.width() - 12.0;
            let lf = FontId::new(if r.height() > 40.0 { 12.5 } else { 12.0 }, theme::semibold_family());
            let label = fit_text(&p, &t.label, &lf, max_w, tc);
            let label = label.unwrap_or_default();
            if !label.is_empty() {
                if r.height() > 40.0 {
                    tp.text(r.min + Vec2::new(7.0, 6.0), Align2::LEFT_TOP, label, lf, tc);
                    if let Some(v) = fit_text(&p, &t.value_text, &FontId::proportional(11.5), max_w, tc) {
                        tp.text(
                            r.min + Vec2::new(7.0, 23.0),
                            Align2::LEFT_TOP,
                            v,
                            FontId::proportional(11.5),
                            MUTED().gamma_multiply(fade),
                        );
                    }
                } else {
                    tp.text(r.left_center() + Vec2::new(7.0, 0.0), Align2::LEFT_CENTER, label, lf, tc);
                }
            }
        }
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let tip = format!("{}\n{}{}", t.label, t.value_text, if t.can_open { "\nClick to open" } else { "" });
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique((id, "tip", i)), egui::PopupAnchor::Pointer).show(
                |ui| {
                    for line in tip.split("\n") {
                        ui.label(line);
                    }
                },
            );
            if resp.clicked() {
                click = if t.can_open { TileClick::Open(t.index) } else { TileClick::Select(t.index) };
                ui.data_mut(|d| d.insert_temp(zoom_key, 0.0_f32));
            }
        }
    }
    click
}

/// Starts the drill animation (used by the "Back" buttons too).
pub fn restart_zoom(ui: &Ui, id: &str) {
    ui.data_mut(|d| d.insert_temp(egui::Id::unique((id, "zoom")), 0.0_f32));
}

// ---------------------------------------------------------------------------------------------
// Small animated history chart
// ---------------------------------------------------------------------------------------------

/// A compact line chart of recent values with a soft fill. The top of the scale eases towards
/// the data so the line does not jump when the scale changes.
pub fn history_chart(ui: &mut Ui, id: &str, values: &[f32], min_max: f32, color: Color32, height: f32, fmt: &dyn Fn(f32) -> String) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), theme::surface([18, 21, 27], [248, 249, 252]));
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0_f32, BORDER()), StrokeKind::Inside);
    let peak = values.iter().cloned().fold(min_max, f32::max);
    // Round the scale up to a pleasant step.
    let mag = 10f32.powf(peak.max(1.0).log10().floor());
    let top_target = (peak / mag).ceil() * mag;
    let top = animated(ui, egui::Id::unique((id, "top")), top_target).max(1e-3);
    let inner = rect.shrink2(Vec2::new(6.0, 6.0));
    for k in 1..3 {
        let y = inner.max.y - inner.height() * k as f32 / 3.0;
        p.line_segment([Pos2::new(inner.min.x, y), Pos2::new(inner.max.x, y)], Stroke::new(1.0_f32, TRACK()));
    }
    if values.len() >= 2 {
        let n = values.len();
        let pts: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = inner.min.x + inner.width() * i as f32 / (n - 1) as f32;
                let y = inner.max.y - inner.height() * (v / top).clamp(0.0, 1.0);
                Pos2::new(x, y)
            })
            .collect();
        let mut fill: Vec<Pos2> = Vec::with_capacity(pts.len() + 2);
        fill.push(Pos2::new(pts[0].x, inner.max.y));
        fill.extend(pts.iter().copied());
        fill.push(Pos2::new(pts[n - 1].x, inner.max.y));
        p.add(egui::Shape::convex_polygon(Vec::new(), Color32::TRANSPARENT, Stroke::NONE));
        p.add(egui::epaint::PathShape::convex_polygon(fill, color.gamma_multiply(0.16), Stroke::NONE));
        p.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
    }
    p.text(rect.left_top() + Vec2::new(8.0, 5.0), Align2::LEFT_TOP, format!("max {}", fmt(top)), FontId::proportional(10.5), MUTED());
    if let Some(last) = values.last() {
        p.text(rect.right_top() + Vec2::new(-8.0, 5.0), Align2::RIGHT_TOP, fmt(*last), FontId::new(11.5, theme::semibold_family()), color);
    }
    let _ = (AMBER, GREEN, RED);
}

/// Palette for treemap tiles: one accent family with gentle variation, plus a colour per kind.
pub fn tile_palette(i: usize) -> Color32 {
    let light = theme::is_light();
    let c: [(u8, u8, u8); 8] = if light {
        [(0, 95, 184), (13, 148, 136), (116, 64, 222), (166, 108, 0), (4, 130, 92), (196, 70, 120), (70, 110, 180), (150, 90, 40)]
    } else {
        [(96, 165, 250), (45, 212, 191), (167, 139, 250), (251, 191, 36), (52, 211, 153), (244, 114, 182), (129, 160, 230), (214, 160, 100)]
    };
    let (r, g, b) = c[i % c.len()];
    Color32::from_rgb(r, g, b)
}
