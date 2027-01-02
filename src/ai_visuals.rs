//! Painter-drawn diagrams for "How models work". Each one is a picture with at most a few
//! words in it; the page puts one short caption under it. The moving parts only animate while the
//! page is on screen. Numbers that are only there to show an idea are marked as illustrations.

#![forbid(unsafe_code)]
use std::time::Duration;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

use crate::icons as icon;
use crate::theme::{self, ACCENT, AMBER, BORDER, CARD, FAINT, GREEN, MUTED, RED, TEAL, TEXT, TRACK, VIOLET};

/// The context size Procwell asks Ollama for.
pub const CONTEXT_TOKENS: u32 = crate::llm::NUM_CTX;

/// Example request used by the context picture: (rules, your question, data from your PC, answer).
/// These are typical sizes for a Chat request, not measurements.
pub const EXAMPLE_TOKENS: [u32; 4] = [700, 60, 5_200, 450];

fn clock(ui: &Ui) -> f32 {
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    ui.input(|i| i.time) as f32
}

fn room(ui: &mut Ui, height: f32) -> (Rect, Painter) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect);
    (rect, p)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn arrow(p: &Painter, from: Pos2, to: Pos2, color: Color32) {
    p.line_segment([from, to], Stroke::new(1.6_f32, color.gamma_multiply(0.8)));
    let d = (to - from).normalized();
    let n = Vec2::new(-d.y, d.x);
    let back = to - d * 8.0;
    p.add(Shape::convex_polygon(vec![to, back + n * 4.5, back - n * 4.5], color, Stroke::NONE));
}

fn panel(p: &Painter, r: Rect, color: Color32) {
    p.rect_filled(r, CornerRadius::same(10), CARD());
    p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.2_f32, color.gamma_multiply(0.6)), egui::StrokeKind::Inside);
}

fn dot(p: &Painter, c: Pos2, color: Color32) {
    p.circle_filled(c, 9.0, color.gamma_multiply(0.25));
    p.circle_filled(c, 5.0, color);
}

fn label(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::proportional(size), color);
}

// ---------------------------------------------------------------------------------------------
// 1 The journey of a question
// ---------------------------------------------------------------------------------------------

/// What the first picture says about this PC.
pub struct FlowInfo {
    pub model: String,
    pub provider: String,
    pub cloud: bool,
    pub gpu_name: Option<String>,
    pub vram_used_gb: Option<f32>,
    pub vram_total_gb: Option<f32>,
}

pub fn flow(ui: &mut Ui, info: &FlowInfo) {
    let t = clock(ui);
    let (rect, p) = room(ui, 158.0);
    let nodes: [(&str, String, String, Color32); 4] = [
        (icon::USER, "You".to_owned(), "a question in Chat".to_owned(), ACCENT()),
        (icon::APP_WINDOW, "Procwell".to_owned(), "adds the facts, shows the answer".to_owned(), VIOLET()),
        (
            icon::ROBOT,
            if info.cloud { info.provider.clone() } else { "Ollama".to_owned() },
            if info.cloud { format!("cloud · {}", info.model) } else { info.model.clone() },
            if info.cloud { AMBER() } else { TEAL() },
        ),
        (
            icon::CIRCUITRY,
            if info.cloud { "Their servers".to_owned() } else { info.gpu_name.clone().unwrap_or_else(|| "Your processor".to_owned()) },
            if info.cloud {
                "the question leaves this PC".to_owned()
            } else {
                match (info.vram_used_gb, info.vram_total_gb) {
                    (Some(u), Some(tot)) => format!("{u:.1} of {tot:.1} GB video memory in use"),
                    _ => "no NVIDIA GPU found: the CPU does the maths".to_owned(),
                }
            },
            if info.cloud { AMBER() } else { GREEN() },
        ),
    ];
    let gap = 46.0;
    let w = ((rect.width() - gap * 3.0) / 4.0).max(90.0);
    let boxes: Vec<Rect> =
        (0..4).map(|i| Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (w + gap), rect.top() + 8.0), Vec2::new(w, 118.0))).collect();
    for (i, ((ic, title, sub, color), r)) in nodes.iter().zip(&boxes).enumerate() {
        panel(&p, *r, *color);
        p.text(Pos2::new(r.center().x, r.top() + 26.0), Align2::CENTER_CENTER, *ic, FontId::proportional(26.0), *color);
        let tg = p.layout(title.clone(), FontId::new(13.5, theme::semibold_family()), TEXT(), w - 14.0);
        let th = tg.size().y;
        p.galley(Pos2::new(r.center().x - tg.size().x / 2.0, r.top() + 48.0), tg, TEXT());
        let sg = p.layout(sub.clone(), FontId::proportional(11.5), MUTED(), w - 14.0);
        p.galley(Pos2::new(r.center().x - sg.size().x / 2.0, r.top() + 52.0 + th), sg, MUTED());
        if i < 3 {
            let y = r.center().y;
            arrow(&p, Pos2::new(r.right() + 4.0, y - 7.0), Pos2::new(r.right() + gap - 4.0, y - 7.0), ACCENT());
            arrow(&p, Pos2::new(r.right() + gap - 4.0, y + 9.0), Pos2::new(r.right() + 4.0, y + 9.0), GREEN());
        }
    }
    // the question hops right through the gaps (blue), then the answer hops back left (green)
    let phase = (t * 0.2).fract();
    let ay = boxes[0].center().y;
    let going = phase < 0.5;
    let q = if going { phase * 2.0 } else { (phase - 0.5) * 2.0 };
    let hops = q * 3.0;
    let gapi = (hops.floor() as usize).min(2);
    let f = smooth(hops - gapi as f32);
    let (gx0, gx1) = (boxes[gapi].right() + 4.0, boxes[gapi + 1].left() - 4.0);
    if going {
        dot(&p, Pos2::new(gx0 + (gx1 - gx0) * f, ay - 7.0), ACCENT());
    } else {
        let gapi = 2 - gapi;
        let (gx0, gx1) = (boxes[gapi].right() + 4.0, boxes[gapi + 1].left() - 4.0);
        dot(&p, Pos2::new(gx1 - (gx1 - gx0) * f, ay + 9.0), GREEN());
    }
    label(&p, Pos2::new(rect.left(), rect.bottom() - 8.0), Align2::LEFT_CENTER, "question →", 11.5, ACCENT());
    label(&p, Pos2::new(rect.left() + 82.0, rect.bottom() - 8.0), Align2::LEFT_CENTER, "← answer", 11.5, GREEN());
}

// ---------------------------------------------------------------------------------------------
// 2 Tokens
// ---------------------------------------------------------------------------------------------

fn token_colors() -> [Color32; 5] {
    [ACCENT(), TEAL(), VIOLET(), AMBER(), GREEN()]
}

fn token_row(ui: &mut Ui, caption: &str, tokens: &[&str]) {
    let (rect, p) = room(ui, 62.0);
    label(&p, Pos2::new(rect.left(), rect.top() + 8.0), Align2::LEFT_CENTER, caption, 12.0, MUTED());
    let mut x = rect.left();
    for (i, tok) in tokens.iter().enumerate() {
        let color = token_colors()[i % token_colors().len()];
        let g = p.layout_no_wrap((*tok).replace(' ', "\u{00A0}"), FontId::monospace(16.0), TEXT());
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 22.0), Vec2::new(g.size().x + 16.0, 32.0));
        p.rect_filled(r, CornerRadius::same(7), color.gamma_multiply(0.30));
        p.rect_stroke(r, CornerRadius::same(7), Stroke::new(1.2_f32, color.gamma_multiply(0.85)), egui::StrokeKind::Inside);
        p.galley(Pos2::new(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, TEXT());
        x = r.right() + 5.0;
    }
    label(&p, Pos2::new(x + 6.0, rect.top() + 38.0), Align2::LEFT_CENTER, &format!("= {} tokens", tokens.len()), 12.5, TEXT());
}

pub fn tokens(ui: &mut Ui) {
    token_row(ui, "A sentence", &["Local", " model", " runs", " on", " your", " PC", "."]);
    token_row(ui, "A rare word is cut into pieces", &["Un", "believ", "ably", " fast"]);
}

// ---------------------------------------------------------------------------------------------
// 3 Next-token prediction
// ---------------------------------------------------------------------------------------------

/// The made-up scores of the picture: (token, share). They add up to 1.
pub const NEXT_TOKEN: [(&str, f32); 5] = [(" Paris", 0.90), (" the", 0.04), (" a", 0.02), (" Lyon", 0.01), ("…others", 0.03)];

pub fn next_token(ui: &mut Ui) {
    let t = clock(ui);
    let (rect, p) = room(ui, 190.0);
    label(
        &p,
        Pos2::new(rect.left(), rect.top() + 10.0),
        Align2::LEFT_CENTER,
        "“The capital of France is …”  →  the model scores every possible next token",
        13.0,
        TEXT(),
    );
    let base = rect.bottom() - 34.0;
    let top = rect.top() + 56.0;
    let bw = 74.0;
    let gap = 26.0;
    let pulse = 0.5 + 0.5 * (t * 2.2).sin();
    for (i, (tok, share)) in NEXT_TOKEN.iter().enumerate() {
        let x = rect.left() + 14.0 + i as f32 * (bw + gap);
        let h = (base - top) * share;
        let r = Rect::from_min_max(Pos2::new(x, base - h.max(3.0)), Pos2::new(x + bw, base));
        let chosen = i == 0;
        let color = if chosen { GREEN() } else { MUTED() };
        p.rect_filled(r, CornerRadius::same(5), color.gamma_multiply(if chosen { 0.6 + 0.3 * pulse } else { 0.45 }));
        label(&p, Pos2::new(r.center().x, r.top() - 10.0), Align2::CENTER_CENTER, &format!("{:.0}%", share * 100.0), 13.0, TEXT());
        p.text(
            Pos2::new(r.center().x, base + 14.0),
            Align2::CENTER_CENTER,
            *tok,
            FontId::monospace(13.0),
            if chosen { GREEN() } else { MUTED() },
        );
    }
    p.line_segment([Pos2::new(rect.left(), base), Pos2::new(rect.left() + 14.0 + 5.0 * (bw + gap), base)], Stroke::new(1.0_f32, BORDER()));
    let x = rect.left() + 14.0 + 5.0 * (bw + gap) + 8.0;
    if x + 150.0 < rect.right() {
        label(&p, Pos2::new(x, top + 20.0), Align2::LEFT_CENTER, "picks one, adds it to", 12.0, MUTED());
        label(&p, Pos2::new(x, top + 38.0), Align2::LEFT_CENTER, "the text, and repeats", 12.0, MUTED());
    }
    label(&p, Pos2::new(rect.right(), rect.top() + 32.0), Align2::RIGHT_CENTER, "illustrative numbers", 11.5, FAINT());
}

// ---------------------------------------------------------------------------------------------
// 4 The context window
// ---------------------------------------------------------------------------------------------

/// How many tokens of the example request are in the window `used_fraction` of the way through its
/// build-up, and the share of the window that leaves.
pub fn context_usage(parts: &[u32; 4], window: u32, built: f32) -> (u32, u32) {
    let total: u32 = parts.iter().sum();
    let used = (f64::from(total) * f64::from(built.clamp(0.0, 1.0))).round() as u32;
    (used, window.saturating_sub(used))
}

pub fn context(ui: &mut Ui) {
    let t = clock(ui);
    let (rect, p) = room(ui, 128.0);
    let window = CONTEXT_TOKENS as f32;
    let bar = Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 26.0), Vec2::new(rect.width(), 38.0));
    p.rect_filled(bar, CornerRadius::same(8), TRACK());
    let built = smooth(((t * 0.3) % 1.6) / 1.2);
    let (used, left) = context_usage(&EXAMPLE_TOKENS, CONTEXT_TOKENS, built);
    let names = ["rules", "your question", "data from your PC", "the answer"];
    let colors = [VIOLET(), ACCENT(), TEAL(), GREEN()];
    let mut x = bar.left();
    let mut shown = 0u32;
    for (i, n) in EXAMPLE_TOKENS.iter().enumerate() {
        let full = bar.width() * *n as f32 / window;
        let part = (used.saturating_sub(shown)).min(*n) as f32 / *n as f32;
        if part > 0.0 {
            let r = Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new((full * part).max(2.0), bar.height()));
            p.rect_filled(r, CornerRadius::same(if i == 0 { 8 } else { 0 }), colors[i].gamma_multiply(0.85));
        }
        shown += n;
        x += full;
    }
    p.rect_stroke(bar, CornerRadius::same(8), Stroke::new(1.2_f32, BORDER()), egui::StrokeKind::Inside);
    label(&p, Pos2::new(bar.left(), rect.top() + 8.0), Align2::LEFT_CENTER, "0", 12.0, MUTED());
    label(
        &p,
        Pos2::new(bar.right(), rect.top() + 8.0),
        Align2::RIGHT_CENTER,
        &format!("{} tokens: the whole window", fmt_k(CONTEXT_TOKENS)),
        12.0,
        TEXT(),
    );
    label(
        &p,
        Pos2::new(bar.center().x, rect.top() + 8.0),
        Align2::CENTER_CENTER,
        &format!("{} used · {} left", fmt_k(used), fmt_k(left)),
        12.5,
        TEXT(),
    );
    let mut lx = rect.left();
    for (i, n) in names.iter().enumerate() {
        p.rect_filled(Rect::from_min_size(Pos2::new(lx, rect.top() + 80.0), Vec2::new(12.0, 12.0)), CornerRadius::same(3), colors[i]);
        let g = p.layout_no_wrap(format!("{n} ≈ {}", fmt_k(EXAMPLE_TOKENS[i])), FontId::proportional(12.5), TEXT());
        let w = g.size().x;
        p.galley(Pos2::new(lx + 18.0, rect.top() + 79.0), g, TEXT());
        lx += 18.0 + w + 22.0;
    }
    label(
        &p,
        Pos2::new(rect.left(), rect.top() + 108.0),
        Align2::LEFT_CENTER,
        "example request: the sizes are typical, not measured",
        11.5,
        FAINT(),
    );
}

pub fn fmt_k(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// 5 Know my PC (RAG)
// ---------------------------------------------------------------------------------------------

fn node_box(p: &Painter, r: Rect, color: Color32, title: &str, sub: &str) {
    panel(p, r, color);
    label(p, Pos2::new(r.center().x, r.bottom() - 26.0), Align2::CENTER_CENTER, title, 12.5, TEXT());
    label(p, Pos2::new(r.center().x, r.bottom() - 11.0), Align2::CENTER_CENTER, sub, 10.5, MUTED());
}

fn doc(p: &Painter, c: Pos2, color: Color32, lines: usize) {
    let r = Rect::from_center_size(c, Vec2::new(24.0, 32.0));
    p.rect_filled(r, CornerRadius::same(3), color.gamma_multiply(0.25));
    p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0_f32, color), egui::StrokeKind::Inside);
    for i in 0..lines {
        let y = r.top() + 7.0 + i as f32 * 6.0;
        p.line_segment(
            [Pos2::new(r.left() + 4.0, y), Pos2::new(r.right() - 4.0 - (i % 2) as f32 * 5.0, y)],
            Stroke::new(1.2_f32, color.gamma_multiply(0.9)),
        );
    }
}

/// Positions of the "meaning map" dots (0..1, 0..1) and which of them is closest to the question.
pub const MAP: [(f32, f32); 11] = [
    (0.12, 0.25),
    (0.30, 0.70),
    (0.22, 0.48),
    (0.78, 0.22),
    (0.85, 0.62),
    (0.62, 0.80),
    (0.45, 0.20),
    (0.70, 0.45),
    (0.55, 0.62),
    (0.15, 0.85),
    (0.90, 0.88),
];
pub const QUERY: (f32, f32) = (0.66, 0.52);

/// Indices of the `k` map points nearest to the query (straight-line distance, which is how the
/// picture stands in for cosine similarity).
pub fn nearest(k: usize) -> Vec<usize> {
    let mut v: Vec<(usize, f32)> = MAP.iter().enumerate().map(|(i, (x, y))| (i, (x - QUERY.0).hypot(y - QUERY.1))).collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v.into_iter().take(k).map(|(i, _)| i).collect()
}

pub fn rag(ui: &mut Ui) {
    let t = clock(ui);
    let (rect, p) = room(ui, 316.0);
    let w = rect.width();
    let gap = 40.0;
    let bw = ((w - gap * 3.0) / 4.0).max(100.0);
    let bh = 116.0;
    // lane captions
    label(&p, Pos2::new(rect.left(), rect.top() + 8.0), Align2::LEFT_CENTER, "1  Build the index (in the background)", 13.0, TEAL());
    label(&p, Pos2::new(rect.left(), rect.top() + 168.0), Align2::LEFT_CENTER, "2  Ask a question", 13.0, VIOLET());
    let lane = |y: f32| -> Vec<Rect> {
        (0..4).map(|i| Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (bw + gap), y), Vec2::new(bw, bh))).collect()
    };
    let a = lane(rect.top() + 22.0);
    let b = lane(rect.top() + 180.0);
    let beat = (t * 1.2) as usize % 4;
    for lane_boxes in [&a, &b] {
        for (i, r) in lane_boxes.iter().enumerate() {
            if i < 3 {
                arrow(
                    &p,
                    Pos2::new(r.right() + 4.0, r.center().y - 10.0),
                    Pos2::new(r.right() + gap - 4.0, r.center().y - 10.0),
                    if i == beat { AMBER() } else { MUTED() },
                );
            }
        }
    }
    // lane 1
    node_box(&p, a[0], ACCENT(), "Your files", "only folders you chose");
    for (i, dx) in [-26.0_f32, 0.0, 26.0].iter().enumerate() {
        doc(&p, a[0].center_top() + Vec2::new(*dx, 32.0), ACCENT(), 3 + i);
    }
    node_box(&p, a[1], AMBER(), "Chunks", "≈3,200 characters each");
    for i in 0..3 {
        let r = Rect::from_center_size(a[1].center_top() + Vec2::new(0.0, 16.0 + i as f32 * 17.0), Vec2::new(70.0, 13.0));
        p.rect_filled(r, CornerRadius::same(3), AMBER().gamma_multiply(0.4));
        p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0_f32, AMBER()), egui::StrokeKind::Inside);
    }
    node_box(&p, a[2], TEAL(), "Numbers", "768 per chunk, from nomic-embed-text");
    for i in 0..3 {
        let y = a[2].top() + 20.0 + i as f32 * 17.0;
        for j in 0..9 {
            let v = (((i * 9 + j) as f32 * 1.7).sin() * 0.5 + 0.5).clamp(0.1, 1.0);
            let r = Rect::from_min_size(Pos2::new(a[2].left() + 14.0 + j as f32 * 9.0, y), Vec2::new(7.0, 12.0 * v + 2.0));
            p.rect_filled(r, CornerRadius::same(1), TEAL().gamma_multiply(0.4 + 0.6 * v));
        }
        label(&p, Pos2::new(a[2].left() + 14.0 + 9.0 * 9.0 + 8.0, y + 6.0), Align2::LEFT_CENTER, "…", 12.0, MUTED());
    }
    node_box(&p, a[3], GREEN(), "Index on this PC", "text + numbers, one file");
    p.text(a[3].center_top() + Vec2::new(0.0, 36.0), Align2::CENTER_CENTER, icon::HARD_DRIVE, FontId::proportional(34.0), GREEN());
    // lane 2
    node_box(&p, b[0], ACCENT(), "Your question", "“when is the invoice due?”");
    p.text(b[0].center_top() + Vec2::new(0.0, 36.0), Align2::CENTER_CENTER, icon::CHAT_CIRCLE_DOTS, FontId::proportional(34.0), ACCENT());
    node_box(&p, b[1], TEAL(), "Same kind of numbers", "so meanings can be compared");
    for j in 0..9 {
        let v = (((j) as f32 * 2.3).cos() * 0.5 + 0.5).clamp(0.1, 1.0);
        let r = Rect::from_min_size(Pos2::new(b[1].left() + 22.0 + j as f32 * 11.0, b[1].top() + 22.0), Vec2::new(8.0, 30.0 * v + 3.0));
        p.rect_filled(r, CornerRadius::same(1), VIOLET().gamma_multiply(0.4 + 0.6 * v));
    }
    node_box(&p, b[2], AMBER(), "Nearest matches", "closest meaning, best 6");
    // Leave room above the title/sub captions painted at the bottom of node_box.
    let map = Rect::from_min_size(b[2].min + Vec2::new(10.0, 8.0), Vec2::new(b[2].width() - 20.0, bh - 58.0));
    let near = nearest(3);
    let q = Pos2::new(map.left() + QUERY.0 * map.width(), map.top() + QUERY.1 * map.height());
    for (i, (x, y)) in MAP.iter().enumerate() {
        let c = Pos2::new(map.left() + x * map.width(), map.top() + y * map.height());
        if near.contains(&i) {
            p.line_segment([q, c], Stroke::new(1.2_f32, AMBER().gamma_multiply(0.8)));
            p.circle_filled(c, 4.5, AMBER());
        } else {
            p.circle_filled(c, 3.0, MUTED().gamma_multiply(0.7));
        }
    }
    p.text(q, Align2::CENTER_CENTER, icon::STAR, FontId::proportional(15.0), VIOLET());
    node_box(&p, b[3], GREEN(), "Answer, with its source", "the model reads only these passages");
    let bubble = Rect::from_min_size(b[3].min + Vec2::new(10.0, 10.0), Vec2::new(b[3].width() - 20.0, 40.0));
    p.rect_filled(bubble, CornerRadius::same(8), GREEN().gamma_multiply(0.2));
    label(&p, bubble.center() - Vec2::new(0.0, 7.0), Align2::CENTER_CENTER, "“Due on 3 March [1]”", 12.0, TEXT());
    label(&p, bubble.center() + Vec2::new(0.0, 9.0), Align2::CENTER_CENTER, "[1] invoices\\march.docx", 10.5, GREEN());
    label(
        &p,
        Pos2::new(rect.right(), rect.bottom() - 2.0),
        Align2::RIGHT_BOTTOM,
        "example text; the matches on the map are made up",
        11.0,
        FAINT(),
    );
}

// ---------------------------------------------------------------------------------------------
// 6 Training
// ---------------------------------------------------------------------------------------------

/// Rough video memory for QLoRA training: the 4-bit base model plus about 1.5 GB for the adapter,
/// the optimiser and the activations at batch size 1 with short examples. A rule of thumb.
pub fn qlora_need_gb(params_b: f32) -> f32 {
    params_b * 4.5 / 8.0 + 1.5
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrainFit {
    Fits,
    Tight,
    No,
}

pub fn qlora_fit(params_b: f32, vram_gb: f32) -> TrainFit {
    let need = qlora_need_gb(params_b);
    if need <= vram_gb * 0.75 {
        TrainFit::Fits
    } else if need <= vram_gb {
        TrainFit::Tight
    } else {
        TrainFit::No
    }
}

/// Loss at `x` (0..1) through a run: a falling curve with a little wobble. The shape is the only
/// thing that is real about it.
pub fn loss_at(x: f32) -> f32 {
    2.4 * (-3.2 * x).exp() + 0.35 + 0.05 * (x * 38.0).sin() * (1.0 - x)
}

pub fn training(ui: &mut Ui, vram_gb: Option<f32>) {
    let t = clock(ui);
    let (rect, p) = room(ui, 220.0);
    let gap = 40.0;
    let bw = ((rect.width() - gap * 3.0) / 4.0).max(100.0);
    let bh = 130.0;
    let boxes: Vec<Rect> =
        (0..4).map(|i| Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (bw + gap), rect.top() + 6.0), Vec2::new(bw, bh))).collect();
    let beat = (t * 1.2) as usize % 4;
    for (i, r) in boxes.iter().enumerate().take(3) {
        arrow(
            &p,
            Pos2::new(r.right() + 4.0, r.center().y),
            Pos2::new(r.right() + gap - 4.0, r.center().y),
            if i == beat { AMBER() } else { MUTED() },
        );
    }
    // 1 data
    node_box(&p, boxes[0], ACCENT(), "Your examples", "a question + the answer you want");
    for i in 0..3 {
        let r = Rect::from_min_size(boxes[0].min + Vec2::new(14.0, 10.0 + i as f32 * 22.0), Vec2::new(bw - 28.0, 18.0));
        p.rect_filled(r, CornerRadius::same(4), ACCENT().gamma_multiply(0.25));
        label(&p, r.left_center() + Vec2::new(6.0, 0.0), Align2::LEFT_CENTER, ["Q → A", "Q → A", "Q → A …"][i], 11.0, TEXT());
    }
    // 2 model + adapter
    node_box(&p, boxes[1], VIOLET(), "The model", "base frozen, adapter learns");
    let base = Rect::from_min_size(boxes[1].min + Vec2::new(14.0, 12.0), Vec2::new(bw - 28.0, 52.0));
    p.rect_filled(base, CornerRadius::same(6), MUTED().gamma_multiply(0.25));
    p.rect_stroke(base, CornerRadius::same(6), Stroke::new(1.0_f32, MUTED()), egui::StrokeKind::Inside);
    label(&p, base.center(), Align2::CENTER_CENTER, "base model, 4-bit (frozen)", 11.0, TEXT());
    let glow = 0.55 + 0.35 * (t * 3.0).sin();
    let ad = Rect::from_min_size(Pos2::new(base.left() + 10.0, base.bottom() + 6.0), Vec2::new((bw - 28.0) * 0.38, 12.0));
    p.rect_filled(ad, CornerRadius::same(4), GREEN().gamma_multiply(glow));
    label(&p, ad.right_center() + Vec2::new(6.0, 0.0), Align2::LEFT_CENTER, "small LoRA adapter", 10.5, GREEN());
    // 3 loss chart
    node_box(&p, boxes[2], AMBER(), "Loss goes down", "how wrong the guesses are");
    let chart = Rect::from_min_size(boxes[2].min + Vec2::new(12.0, 10.0), Vec2::new(bw - 24.0, bh - 52.0));
    p.rect_stroke(chart, CornerRadius::same(3), Stroke::new(1.0_f32, BORDER()), egui::StrokeKind::Inside);
    let prog = ((t * 0.25) % 1.4 / 1.1).min(1.0);
    let n = 60;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| i as f32 / n as f32)
        .take_while(|x| *x <= prog)
        .map(|x| Pos2::new(chart.left() + x * chart.width(), chart.bottom() - 4.0 - (loss_at(x) - 0.3) / 2.5 * (chart.height() - 8.0)))
        .collect();
    if pts.len() > 1 {
        p.add(Shape::line(pts.clone(), Stroke::new(2.0_f32, AMBER())));
        if let Some(last) = pts.last() {
            p.circle_filled(*last, 3.5, AMBER());
        }
    }
    // 4 result
    node_box(&p, boxes[3], GREEN(), "Result: a tiny add-on file", "a few MB, kept next to the model");
    p.text(boxes[3].center_top() + Vec2::new(-22.0, 38.0), Align2::CENTER_CENTER, icon::PACKAGE, FontId::proportional(34.0), GREEN());
    label(&p, boxes[3].center_top() + Vec2::new(24.0, 38.0), Align2::CENTER_CENTER, "+", 24.0, MUTED());
    label(&p, boxes[3].center_top() + Vec2::new(46.0, 38.0), Align2::CENTER_CENTER, "model", 12.0, TEXT());
    // loop arrow under the boxes (clear of "The model" bottom border)
    let stub_gap = 12.0;
    let y = boxes[0].bottom() + 22.0;
    p.line_segment(
        [Pos2::new(boxes[2].center().x, boxes[2].bottom() + stub_gap), Pos2::new(boxes[2].center().x, y)],
        Stroke::new(1.4_f32, MUTED()),
    );
    arrow(&p, Pos2::new(boxes[2].center().x, y), Pos2::new(boxes[1].center().x + 1.0, y), MUTED());
    arrow(&p, Pos2::new(boxes[1].center().x, y), Pos2::new(boxes[1].center().x, boxes[1].bottom() + stub_gap), MUTED());
    label(
        &p,
        Pos2::new(boxes[1].center().x + (boxes[2].center().x - boxes[1].center().x) / 2.0, y + 14.0),
        Align2::CENTER_CENTER,
        "adjust the adapter, repeat (200 steps in the bundled job)",
        11.5,
        MUTED(),
    );
    let _ = (RED(), vram_gb);
}

/// Bars of "how much video memory training needs" for four model sizes against this GPU.
pub fn training_fit(ui: &mut Ui, vram_gb: Option<f32>) {
    let vram = vram_gb.unwrap_or(4.0);
    let (rect, p) = room(ui, 160.0);
    label(
        &p,
        Pos2::new(rect.left(), rect.top() + 8.0),
        Align2::LEFT_CENTER,
        &format!(
            "QLoRA training memory vs your {} video memory (rule of thumb)",
            if vram_gb.is_some() { format!("{vram:.0} GB") } else { "4 GB (typical laptop)".to_owned() }
        ),
        12.5,
        TEXT(),
    );
    let scale = rect.width().min(560.0) - 160.0;
    let maxgb = (vram * 1.8).max(8.0);
    let x0 = rect.left() + 120.0;
    for (i, (name, params)) in [("0.5B (bundled job)", 0.5_f32), ("1.5B", 1.5), ("3B", 3.0), ("7B", 7.0)].iter().enumerate() {
        let y = rect.top() + 40.0 + i as f32 * 28.0;
        let need = qlora_need_gb(*params);
        let f = qlora_fit(*params, vram);
        let color = match f {
            TrainFit::Fits => GREEN(),
            TrainFit::Tight => AMBER(),
            TrainFit::No => RED(),
        };
        label(&p, Pos2::new(rect.left(), y + 10.0), Align2::LEFT_CENTER, name, 12.5, TEXT());
        let track = Rect::from_min_size(Pos2::new(x0, y + 2.0), Vec2::new(scale, 16.0));
        p.rect_filled(track, CornerRadius::same(4), TRACK());
        p.rect_filled(
            Rect::from_min_size(track.min, Vec2::new(scale * (need / maxgb).min(1.0), 16.0)),
            CornerRadius::same(4),
            color.gamma_multiply(0.8),
        );
        let vx = x0 + scale * vram / maxgb;
        p.line_segment([Pos2::new(vx, y - 2.0), Pos2::new(vx, y + 22.0)], Stroke::new(1.6_f32, TEXT()));
        label(
            &p,
            Pos2::new(x0 + scale + 10.0, y + 10.0),
            Align2::LEFT_CENTER,
            &format!(
                "≈{need:.1} GB  {}",
                match f {
                    TrainFit::Fits => "fits",
                    TrainFit::Tight => "tight",
                    TrainFit::No => "does not fit",
                }
            ),
            12.0,
            color,
        );
    }
    label(&p, Pos2::new(x0 + scale * vram / maxgb + 4.0, rect.top() + 28.0), Align2::LEFT_CENTER, "your video memory", 10.5, TEXT());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_picture_uses_the_real_window() {
        assert_eq!(CONTEXT_TOKENS, 12_288);
        let total: u32 = EXAMPLE_TOKENS.iter().sum();
        assert!(total < CONTEXT_TOKENS, "the example request must fit the window");
        assert_eq!(context_usage(&EXAMPLE_TOKENS, CONTEXT_TOKENS, 0.0), (0, 12_288));
        assert_eq!(context_usage(&EXAMPLE_TOKENS, CONTEXT_TOKENS, 1.0), (total, 12_288 - total));
        assert_eq!(context_usage(&EXAMPLE_TOKENS, CONTEXT_TOKENS, 7.0).0, total, "clamped");
        assert_eq!(fmt_k(12_288), "12,288");
        assert_eq!(fmt_k(60), "60");
    }

    #[test]
    fn next_token_shares_add_up() {
        let s: f32 = NEXT_TOKEN.iter().map(|x| x.1).sum();
        assert!((s - 1.0).abs() < 1e-4);
        assert!(NEXT_TOKEN.iter().skip(1).all(|x| x.1 < NEXT_TOKEN[0].1));
    }

    #[test]
    fn the_map_picks_the_closest_points() {
        let n = nearest(3);
        assert_eq!(n.len(), 3);
        let d = |i: usize| (MAP[i].0 - QUERY.0).hypot(MAP[i].1 - QUERY.1);
        let far = (0..MAP.len()).filter(|i| !n.contains(i)).map(d).fold(f32::MAX, f32::min);
        assert!(n.iter().all(|i| d(*i) <= far));
    }

    #[test]
    fn what_fits_a_4_gb_card_for_training() {
        assert_eq!(qlora_fit(0.5, 4.0), TrainFit::Fits);
        assert_eq!(qlora_fit(1.5, 4.0), TrainFit::Fits);
        assert_eq!(qlora_fit(3.0, 4.0), TrainFit::Tight);
        assert_eq!(qlora_fit(7.0, 4.0), TrainFit::No);
        assert_eq!(qlora_fit(7.0, 24.0), TrainFit::Fits);
        // the bundled default job (0.5B) is the one the page says fits
        let (a, b) = (loss_at(0.0), loss_at(1.0));
        assert!(a > b + 1.5, "loss falls: {a} -> {b}");
    }
}
