//! Alternative views for Disk usage, Memory and Visualize (v0.14.0): sunburst, sorted bar
//! list and table, plus the segmented switcher that picks one. Layout maths is pure and
//! tested; drawing reads a cached layout and only recomputes it when the data or size changes.

#![forbid(unsafe_code)]

use std::hash::{Hash, Hasher};

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::theme::{self, MUTED, TEXT};
use crate::viz_ui::{fit_text, Tile, TileClick};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Treemap,
    Sunburst,
    Bars,
    Table,
    Bubbles,
}

impl View {
    pub fn key(self) -> &'static str {
        match self {
            View::Treemap => "treemap",
            View::Sunburst => "sunburst",
            View::Bars => "bars",
            View::Table => "table",
            View::Bubbles => "bubbles",
        }
    }
    pub fn parse(s: &str) -> Option<View> {
        Some(match s.trim() {
            "treemap" => View::Treemap,
            "sunburst" => View::Sunburst,
            "bars" => View::Bars,
            "table" => View::Table,
            "bubbles" => View::Bubbles,
            _ => return None,
        })
    }
    fn label(self) -> &'static str {
        match self {
            View::Treemap => "Treemap",
            View::Sunburst => "Sunburst",
            View::Bars => "Bar list",
            View::Table => "Table",
            View::Bubbles => "Bubble map",
        }
    }
}

/// Views file in the settings folder: one "page=view" line per page.
fn views_path() -> std::path::PathBuf {
    crate::cmd::app_config_dir().join("views.txt")
}

pub fn load_view(page: &str, default: View) -> View {
    let Ok(text) = std::fs::read_to_string(views_path()) else { return default };
    text.lines().filter_map(|l| l.split_once('=')).find(|(p, _)| p.trim() == page).and_then(|(_, v)| View::parse(v)).unwrap_or(default)
}

pub fn save_view(page: &str, view: View) {
    let path = views_path();
    let mut lines: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.split_once('=').is_some_and(|(p, _)| p.trim() != page))
        .map(|l| l.to_owned())
        .collect();
    lines.push(format!("{page}={}", view.key()));
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

/// Segmented switcher. Returns true when the choice changed.
pub fn switcher(ui: &mut Ui, id: &str, current: &mut View, options: &[View]) -> bool {
    let mut changed = false;
    egui::Frame::new().fill(theme::TRACK()).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for &opt in options {
                let selected = *current == opt;
                let text = egui::RichText::new(opt.label()).size(12.5);
                let text = if selected { text.color(theme::ACCENT()).family(theme::semibold_family()) } else { text.color(MUTED()) };
                let mut b = egui::Button::new(text).corner_radius(CornerRadius::same(6)).min_size(Vec2::new(0.0, 24.0));
                b = if selected {
                    b.fill(theme::CARD()).stroke(Stroke::new(1.0_f32, theme::BORDER()))
                } else {
                    b.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
                };
                let r = ui.add(b);
                ui.ctx().check_for_id_clash(r.id, Rect::NOTHING, "view switcher");
                let _ = id;
                if r.clicked() && !selected {
                    *current = opt;
                    changed = true;
                }
            }
        });
    });
    changed
}

#[allow(dead_code)]
fn hash_tiles(tiles: &[Tile], extra: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    extra.hash(&mut h);
    theme::is_light().hash(&mut h);
    for t in tiles {
        t.label.hash(&mut h);
        t.value.to_bits().hash(&mut h);
        t.value_text.hash(&mut h);
        t.index.hash(&mut h);
        t.color.to_array().hash(&mut h);
    }
    h.finish()
}

fn sorted_order(tiles: &[Tile]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..tiles.len()).filter(|&i| tiles[i].value > 0.0).collect();
    order.sort_by(|&a, &b| tiles[b].value.total_cmp(&tiles[a].value).then_with(|| tiles[a].label.cmp(&tiles[b].label)));
    order
}

// ---------------------------------------------------------------------------------------------
// Sunburst layout (pure maths)
// ---------------------------------------------------------------------------------------------

/// One node of the hierarchy shown by the sunburst. Children of the root form the inner ring.
#[derive(Clone, Debug)]
pub struct SunNode {
    pub label: String,
    pub value: f64,
    pub value_text: String,
    /// Index in the caller's list of top-level items (for clicks), for every node of a branch.
    pub top: usize,
    pub can_open: bool,
    /// When false, a click must not Select/Open via the inherited `top` index (aggregates).
    pub selectable: bool,
    pub color: Color32,
    pub children: Vec<SunNode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arc {
    /// Ring number, 0 = innermost ring of children.
    pub ring: usize,
    pub a0: f32,
    pub a1: f32,
    /// Path of child indices from the root to this node.
    pub path: Vec<usize>,
    pub top: usize,
    pub can_open: bool,
    pub selectable: bool,
}

/// Start angle: 12 o'clock, clockwise.
pub const START: f32 = -std::f32::consts::FRAC_PI_2;

/// Lays out rings. Each node's children share its angular span in proportion to their value.
/// Nodes whose span is under `min_span` radians are left out (too small to see or click).
pub fn sunburst_layout(root: &SunNode, rings: usize, min_span: f32) -> Vec<Arc> {
    let mut out = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn rec(node: &SunNode, ring: usize, rings: usize, a0: f32, a1: f32, path: &mut Vec<usize>, min_span: f32, out: &mut Vec<Arc>) {
        if ring >= rings || node.children.is_empty() {
            return;
        }
        let total: f64 = node.children.iter().map(|c| c.value.max(0.0)).sum();
        if total <= 0.0 {
            return;
        }
        let span = a1 - a0;
        let mut a = a0;
        for (i, c) in node.children.iter().enumerate() {
            let w = span * (c.value.max(0.0) / total) as f32;
            let (s, e) = (a, a + w);
            a = e;
            if w < min_span || c.value <= 0.0 {
                continue;
            }
            path.push(i);
            out.push(Arc { ring, a0: s, a1: e.min(a1), path: path.clone(), top: c.top, can_open: c.can_open, selectable: c.selectable });
            rec(c, ring + 1, rings, s, e.min(a1), path, min_span, out);
            path.pop();
        }
    }
    rec(root, 0, rings, START, START + std::f32::consts::TAU, &mut Vec::new(), min_span, &mut out);
    out
}

/// Radii of the rings: (inner hole radius, ring thickness).
pub fn ring_radii(radius: f32, rings: usize) -> (f32, f32) {
    let hole = radius * 0.34;
    let t = (radius - hole) / rings.max(1) as f32;
    (hole, t)
}

/// Which arc is under a point, given the centre and radii.
pub fn sunburst_hit(arcs: &[Arc], center: Pos2, p: Pos2, hole: f32, thickness: f32, rings: usize) -> Option<usize> {
    let d = (p - center).length();
    if d < hole || thickness <= 0.0 {
        return None;
    }
    let ring = ((d - hole) / thickness).floor() as usize;
    if ring >= rings {
        return None;
    }
    let mut ang = (p - center).angle();
    // Normalise into [START, START + TAU).
    while ang < START {
        ang += std::f32::consts::TAU;
    }
    while ang >= START + std::f32::consts::TAU {
        ang -= std::f32::consts::TAU;
    }
    arcs.iter().position(|a| a.ring == ring && ang >= a.a0 && ang < a.a1)
}

pub fn sun_at<'a>(root: &'a SunNode, path: &[usize]) -> Option<&'a SunNode> {
    let mut n = root;
    for &i in path {
        n = n.children.get(i)?;
    }
    Some(n)
}

fn lighten(c: Color32, ring: usize) -> Color32 {
    let base =
        if theme::is_light() { crate::theme::lerp_color(c, theme::CARD(), 0.45) } else { crate::theme::lerp_color(c, theme::BG(), 0.4) };
    crate::theme::lerp_color(base, if theme::is_light() { theme::CARD() } else { theme::BG() }, 0.12 * ring as f32)
}

#[derive(Clone)]
struct SunCache {
    key: u64,
    arcs: Vec<Arc>,
}

fn hash_sun(n: &SunNode, h: &mut std::collections::hash_map::DefaultHasher) {
    n.label.hash(h);
    n.value.to_bits().hash(h);
    n.children.len().hash(h);
    for c in &n.children {
        hash_sun(c, h);
    }
}

/// Draws a sunburst. Clicking a segment that can be opened returns Open(top index).
pub fn sunburst(ui: &mut Ui, id: &str, root: &SunNode, height: f32) -> TileClick {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(12), theme::surface([18, 21, 27], [248, 249, 252]));
    if root.children.is_empty() {
        p.text(rect.center(), Align2::CENTER_CENTER, "Nothing to show here.", FontId::proportional(theme::BODY), MUTED());
        return TileClick::None;
    }
    let rings = 3usize;
    let radius = (rect.height().min(rect.width()) / 2.0 - 8.0).max(20.0);
    let center = rect.center();
    let (hole, thick) = ring_radii(radius, rings);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hash_sun(root, &mut h);
    let key = h.finish();
    let ck = egui::Id::unique((id, "sun_cache"));
    let cache = ui.data(|d| d.get_temp::<SunCache>(ck)).filter(|c| c.key == key).unwrap_or_else(|| {
        let c = SunCache { key, arcs: sunburst_layout(root, rings, 0.004) };
        ui.data_mut(|d| d.insert_temp(ck, c.clone()));
        c
    });
    let resp = ui.interact(rect, egui::Id::unique((id, "sun")), Sense::click());
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|pt| rect.contains(*pt));
    let hover = pointer.and_then(|pt| sunburst_hit(&cache.arcs, center, pt, hole, thick, rings));
    for (k, a) in cache.arcs.iter().enumerate() {
        let Some(node) = sun_at(root, &a.path) else { continue };
        let r0 = hole + thick * a.ring as f32 + 1.0;
        let r1 = r0 + thick - 2.0;
        let steps = (((a.a1 - a.a0) * r1 / 4.0).ceil() as usize).clamp(2, 96);
        let mut pts = Vec::with_capacity(steps * 2 + 2);
        for s in 0..=steps {
            let t = a.a0 + (a.a1 - a.a0) * s as f32 / steps as f32;
            pts.push(center + Vec2::angled(t) * r1);
        }
        for s in (0..=steps).rev() {
            let t = a.a0 + (a.a1 - a.a0) * s as f32 / steps as f32;
            pts.push(center + Vec2::angled(t) * r0);
        }
        let hovered = hover == Some(k);
        let fill = lighten(node.color, a.ring);
        let fill = if hovered { crate::theme::lerp_color(fill, node.color, 0.35) } else { fill };
        p.add(egui::Shape::convex_polygon(pts, fill, Stroke::new(1.0_f32, theme::CARD())));
        // Label along the middle of the arc, only when it fits inside the segment.
        let span = a.a1 - a.a0;
        let mid = (a.a0 + a.a1) / 2.0;
        let rm = (r0 + r1) / 2.0;
        let arc_len = span * rm;
        let radial = r1 - r0;
        if arc_len > 34.0 && radial > 16.0 {
            let font = FontId::new(11.5, theme::semibold_family());
            let avail = (arc_len - 8.0).min(radial * 3.0);
            if let Some(label) = fit_text(&p, &node.label, &font, avail, TEXT()) {
                let pos = center + Vec2::angled(mid) * rm;
                // Keep text upright-ish: rotate with the arc, flipped on the left half.
                let mut angle = mid + std::f32::consts::FRAC_PI_2;
                let norm = angle.rem_euclid(std::f32::consts::TAU);
                if norm > std::f32::consts::FRAC_PI_2 && norm < 3.0 * std::f32::consts::FRAC_PI_2 {
                    angle += std::f32::consts::PI;
                }
                let galley = p.layout_no_wrap(label, font, TEXT());
                let shape = egui::epaint::TextShape::new(pos - galley.size() / 2.0, galley, TEXT()).with_angle(angle);
                // Rotated about the galley origin; recentre by rotating the offset.
                let mut shape = shape;
                let off = Vec2::angled(angle) * 0.0;
                let half = shape.galley.size() / 2.0;
                let rot = Vec2::new(half.x * angle.cos() - half.y * angle.sin(), half.x * angle.sin() + half.y * angle.cos());
                shape.pos = pos - rot + off;
                p.add(shape);
            }
        }
    }
    // Centre: total.
    p.circle_filled(center, hole - 2.0, theme::CARD());
    p.circle_stroke(center, hole - 2.0, Stroke::new(1.0_f32, theme::BORDER()));
    let total: f64 = root.children.iter().map(|c| c.value.max(0.0)).sum();
    let _ = total;
    let cf = FontId::new(theme::CAPTION, theme::semibold_family());
    if let Some(l) = fit_text(&p, &root.label, &cf, (hole - 8.0) * 1.6, TEXT()) {
        p.text(center - Vec2::new(0.0, 8.0), Align2::CENTER_CENTER, l, cf, TEXT());
    }
    if !root.value_text.is_empty() {
        let vf = FontId::new(theme::CAPTION, theme::tabular_semibold_family());
        if let Some(v) = fit_text(&p, &root.value_text, &vf, (hole - 8.0) * 1.6, MUTED()) {
            p.text(center + Vec2::new(0.0, 9.0), Align2::CENTER_CENTER, v, vf, MUTED());
        }
    }
    if let Some(k) = hover {
        if let Some(node) = sun_at(root, &cache.arcs[k].path) {
            resp.clone().on_hover_text(format!("{}\n{}", node.label, node.value_text));
        }
    }
    if resp.clicked() {
        if let Some(pt) = resp.interact_pointer_pos() {
            if let Some(k) = sunburst_hit(&cache.arcs, center, pt, hole, thick, rings) {
                let a = &cache.arcs[k];
                if a.can_open {
                    return TileClick::Open(a.top);
                }
                // Aggregates inherit a parent `top` for layout; they must not Select that parent.
                if a.selectable {
                    return TileClick::Select(a.top);
                }
            }
        }
    }
    TileClick::None
}

// ---------------------------------------------------------------------------------------------
// Sorted bar list
// ---------------------------------------------------------------------------------------------

/// Bar length as a fraction of the largest value.
pub fn bar_fraction(value: f64, max: f64) -> f32 {
    if max <= 0.0 || value <= 0.0 {
        0.0
    } else {
        (value / max).clamp(0.0, 1.0) as f32
    }
}

pub fn bar_list(ui: &mut Ui, id: &str, tiles: &[Tile]) -> TileClick {
    let mut click = TileClick::None;
    let order = sorted_order(tiles);
    if order.is_empty() {
        ui.label(crate::theme::muted("Nothing to show here."));
        return click;
    }
    let total: f64 = order.iter().map(|&i| tiles[i].value).sum();
    let max = tiles[order[0]].value;
    let row_h = 28.0;
    let full = ui.available_width();
    let label_w = (full * 0.30).clamp(120.0, 320.0);
    let value_w = 190.0_f32.min(full * 0.3);
    for &i in &order {
        let t = &tiles[i];
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(full, row_h), Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(6), theme::TRACK());
        }
        let lf = FontId::new(12.5, theme::semibold_family());
        let label = fit_text(p, &t.label, &lf, label_w - 10.0, TEXT()).unwrap_or_default();
        p.text(Pos2::new(rect.left() + 4.0, rect.center().y), Align2::LEFT_CENTER, label, lf, TEXT());
        let bx0 = rect.left() + label_w;
        let bx1 = (rect.right() - value_w - 8.0).max(bx0 + 10.0);
        let bar = Rect::from_min_max(Pos2::new(bx0, rect.center().y - 7.0), Pos2::new(bx1, rect.center().y + 7.0));
        p.rect_filled(bar, CornerRadius::same(4), theme::TRACK());
        let mut f = bar;
        f.set_width((bar.width() * bar_fraction(t.value, max)).max(2.0));
        let col = if theme::is_light() { crate::theme::lerp_color(t.color, theme::CARD(), 0.15) } else { t.color };
        p.rect_filled(f, CornerRadius::same(4), col);
        // Right-aligned value with a smaller muted unit, then the share.
        let share = if total > 0.0 { t.value * 100.0 / total } else { 0.0 };
        let share_txt = crate::procs::fmt_percent(share as f32);
        let sf = FontId::new(theme::CAPTION, theme::tabular_family());
        let sw = 44.0;
        p.text(Pos2::new(rect.right() - 4.0, rect.center().y), Align2::RIGHT_CENTER, share_txt, sf, MUTED());
        let vf = FontId::new(12.5, theme::tabular_semibold_family());
        let (num, unit) = theme::split_value_unit(&t.value_text);
        let num = num.split("  ·  ").next().unwrap_or(num).to_owned();
        let unit = if unit.is_empty() { String::new() } else { unit.split("  ·  ").next().unwrap_or("").to_owned() };
        let right = rect.right() - sw - 10.0;
        let ng = p.layout_no_wrap(num.clone(), vf, TEXT());
        p.galley(
            Pos2::new(
                right
                    - ng.size().x
                    - if unit.is_empty() {
                        0.0
                    } else {
                        3.0 + p.layout_no_wrap(unit.clone(), FontId::proportional(11.0), MUTED()).size().x
                    },
                rect.center().y - ng.size().y / 2.0,
            ),
            ng,
            TEXT(),
        );
        if !unit.is_empty() {
            p.text(Pos2::new(right, rect.center().y), Align2::RIGHT_CENTER, unit, FontId::proportional(11.0), MUTED());
        }
        let resp = resp.on_hover_text(format!("{}\n{}", t.label, t.value_text));
        if resp.clicked() {
            click = if t.can_open { TileClick::Open(t.index) } else { TileClick::Select(t.index) };
        }
    }
    let _ = id;
    click
}

// ---------------------------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------------------------

pub fn table(ui: &mut Ui, id: &str, tiles: &[Tile], value_header: &str) -> TileClick {
    use egui_extras::{Column, TableBuilder};
    let mut click = TileClick::None;
    let order = sorted_order(tiles);
    let total: f64 = order.iter().map(|&i| tiles[i].value).sum();
    let max = order.first().map(|&i| tiles[i].value).unwrap_or(0.0);
    TableBuilder::new(ui)
        .id_salt(id)
        .striped(true)
        .sense(Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::remainder().at_least(160.0))
        .column(Column::exact(120.0))
        .column(Column::exact(70.0))
        .column(Column::remainder().at_least(80.0))
        .header(28.0, |mut h| {
            for (t, right) in [("Name", false), (value_header, true), ("Share", true), ("", false)] {
                h.col(|ui| {
                    let l = egui::RichText::new(t).size(11.5).color(MUTED());
                    if right {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(l);
                        });
                    } else {
                        ui.label(l);
                    }
                });
            }
        })
        .body(|body| {
            body.rows(28.0, order.len(), |mut row| {
                let i = order[row.index()];
                let t = &tiles[i];
                row.col(|ui| {
                    ui.label(egui::RichText::new(&t.label).color(TEXT()));
                });
                row.col(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::value_label(ui, &t.value_text, 12.5, true, TEXT());
                    });
                });
                let share = if total > 0.0 { t.value * 100.0 / total } else { 0.0 };
                row.col(|ui| {
                    theme::num_cell(ui, crate::procs::fmt_percent(share as f32), TEXT());
                });
                row.col(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new((ui.available_width() - 8.0).max(10.0), 8.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(4), theme::TRACK());
                    let mut f = r;
                    f.set_width((r.width() * bar_fraction(t.value, max)).max(2.0));
                    ui.painter().rect_filled(f, CornerRadius::same(4), theme::ACCENT());
                });
                let r = row.response().on_hover_text(format!("{}\n{}", t.label, t.value_text));
                if r.clicked() {
                    click = if t.can_open { TileClick::Open(t.index) } else { TileClick::Select(t.index) };
                }
            });
        });
    click
}

/// Height for a chart so it fits the space still visible below the cursor (at 1024x650 the
/// fixed 420-440 pt charts ran past the bottom of the window).
pub fn fit_height(ui: &egui::Ui, reserve: f32, max: f32) -> f32 {
    let visible = ui.clip_rect().bottom() - ui.next_widget_position().y - reserve;
    // Never taller than the space that is actually visible: a 140 pt floor pushed the Memory
    // sunburst past the bottom of a 1024x650 window.
    if visible < 40.0 {
        40.0
    } else {
        visible.min(max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(label: &str, value: f64, top: usize, children: Vec<SunNode>) -> SunNode {
        SunNode {
            label: label.into(),
            value,
            value_text: String::new(),
            top,
            can_open: !children.is_empty(),
            selectable: true,
            color: Color32::BLUE,
            children,
        }
    }

    #[test]
    fn sunburst_spans_are_proportional_and_nested() {
        let root =
            n("root", 100.0, 0, vec![n("a", 75.0, 0, vec![n("a1", 50.0, 0, vec![]), n("a2", 25.0, 0, vec![])]), n("b", 25.0, 1, vec![])]);
        let arcs = sunburst_layout(&root, 3, 0.0);
        assert_eq!(arcs.len(), 4);
        let tau = std::f32::consts::TAU;
        let a = &arcs[0];
        assert!((a.a1 - a.a0 - tau * 0.75).abs() < 1e-4);
        let b = arcs.iter().find(|x| x.top == 1 && x.ring == 0).unwrap();
        assert!((b.a1 - b.a0 - tau * 0.25).abs() < 1e-4);
        assert!((b.a1 - (START + tau)).abs() < 1e-4, "last segment ends where the circle ends");
        let a1 = arcs.iter().find(|x| x.path == vec![0, 0]).unwrap();
        assert_eq!(a1.ring, 1);
        assert!((a1.a0 - a.a0).abs() < 1e-5);
        assert!((a1.a1 - a1.a0 - tau * 0.5).abs() < 1e-4);
        // Children never extend past their parent.
        for c in arcs.iter().filter(|x| x.ring == 1) {
            assert!(c.a0 >= a.a0 - 1e-5 && c.a1 <= a.a1 + 1e-5);
        }
    }

    #[test]
    fn sunburst_drops_tiny_segments_and_limits_rings() {
        let root = n(
            "root",
            1000.0,
            0,
            vec![n("big", 999.0, 0, vec![n("x", 999.0, 0, vec![n("deep", 999.0, 0, vec![])])]), n("tiny", 1.0, 1, vec![])],
        );
        let arcs = sunburst_layout(&root, 2, 0.01);
        assert!(arcs.iter().all(|a| a.top == 0));
        assert!(arcs.iter().all(|a| a.ring < 2));
    }

    #[test]
    fn hit_test_finds_ring_and_angle() {
        let root = n("root", 100.0, 0, vec![n("a", 50.0, 0, vec![n("a1", 50.0, 0, vec![])]), n("b", 50.0, 1, vec![])]);
        let arcs = sunburst_layout(&root, 3, 0.0);
        let c = Pos2::new(100.0, 100.0);
        let (hole, t) = ring_radii(90.0, 3);
        // Just right of 12 o'clock in ring 0 -> "a".
        let p = c + Vec2::angled(START + 0.2) * (hole + t * 0.5);
        let k = sunburst_hit(&arcs, c, p, hole, t, 3).unwrap();
        assert_eq!(arcs[k].top, 0);
        // Ring 1 at the same angle -> a1.
        let p = c + Vec2::angled(START + 0.2) * (hole + t * 1.5);
        let k = sunburst_hit(&arcs, c, p, hole, t, 3).unwrap();
        assert_eq!(arcs[k].path, vec![0, 0]);
        // Bottom (6 o'clock) -> "b".
        let p = c + Vec2::angled(START + std::f32::consts::PI + 0.3) * (hole + t * 0.5);
        let k = sunburst_hit(&arcs, c, p, hole, t, 3).unwrap();
        assert_eq!(arcs[k].top, 1);
        // Centre hole and outside: nothing.
        assert!(sunburst_hit(&arcs, c, c, hole, t, 3).is_none());
        assert!(sunburst_hit(&arcs, c, c + Vec2::new(200.0, 0.0), hole, t, 3).is_none());
    }

    #[test]
    fn bar_fractions() {
        assert_eq!(bar_fraction(50.0, 100.0), 0.5);
        assert_eq!(bar_fraction(0.0, 100.0), 0.0);
        assert_eq!(bar_fraction(5.0, 0.0), 0.0);
        assert_eq!(bar_fraction(150.0, 100.0), 1.0);
    }

    #[test]
    fn view_keys_round_trip() {
        for v in [View::Treemap, View::Sunburst, View::Bars, View::Table, View::Bubbles] {
            assert_eq!(View::parse(v.key()), Some(v));
        }
        assert_eq!(View::parse("nope"), None);
    }
}
