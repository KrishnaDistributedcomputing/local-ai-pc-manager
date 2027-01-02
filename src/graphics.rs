//! Page header illustrations (v0.15.0), generated with ChatGPT (GPT-6.3 Astra).
//!
//! Each page can have a wide 3:1 illustration with empty space on the left, where the page title
//! and subtitle are drawn. Images are embedded as WebP (`graphics_assets.rs`, produced by
//! `tools/import_graphics.py`). Nothing is decoded at start-up: the first time a page with art is
//! shown, its image is decoded on a worker thread and uploaded as a texture on the UI thread when
//! it is ready. Textures stay cached for the rest of the session. A page without art keeps the
//! plain header.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, CornerRadius, FontId, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::graphics_assets::{EXTRA_ART, HOWTO_ART, PAGE_ART};
use crate::theme::{self, how_it_works_button, request_explain, semibold_family};

/// Illustration file name (without extension) for a page title, or None for pages without art.
pub fn art_name(title: &str) -> Option<&'static str> {
    Some(match title {
        "Dashboard" => "dashboard",
        "Processes" => "processes",
        "Disk usage" => "disk-usage",
        "Memory" => "memory",
        "Startup entries" => "startup",
        "Know my PC" => "know-my-pc",
        "System Monitor" => "system-monitor",
        "Battery" => "battery",
        "Inventory" => "inventory",
        "Software" => "software",
        "Duplicate apps" => "duplicate-apps",
        "Patches" => "patches",
        "Services" => "services",
        "Event Logs" => "event-logs",
        "Scheduled Tasks" => "scheduled-tasks",
        "Security" => "security",
        "Reports" => "reports",
        "Visualize" => "visualize",
        "Find file or window" => "find-file",
        "Trust check" => "trust-check",
        "Network" => "network",
        "Agents" => "agents",
        "Chat with your PC" => "chat-with-pc",
        "Models" => "ai-providers",
        "Self-healing" => "self-healing",
        "How models work" => "local-ai",
        "Launch" => "launch",
        "Guide" => "help",
        // No Settings art yet: reuse the Services illustration.
        "Settings" => "services",
        _ => return None,
    })
}

/// Key under which a "How it works" illustration is cached (kept apart from the page header names).
fn howto_key(page: &str) -> &'static str {
    match page {
        "dashboard" => "howto-dashboard",
        "processes" => "howto-processes",
        "disk-usage" => "howto-disk-usage",
        "memory" => "howto-memory",
        "startup" => "howto-startup",
        "security" => "howto-security",
        "services" => "howto-services",
        "event-logs" => "howto-event-logs",
        "scheduled-tasks" => "howto-scheduled-tasks",
        "network" => "howto-network",
        "self-healing" => "howto-self-healing",
        "chat-with-pc" => "howto-chat-with-pc",
        _ => "",
    }
}

fn embedded(name: &str) -> Option<(&'static str, &'static [u8])> {
    if let Some(page) = name.strip_prefix("howto-") {
        let bytes = HOWTO_ART.iter().find(|(n, _)| *n == page).map(|(_, b)| *b)?;
        let key = howto_key(page);
        return (!key.is_empty()).then_some((key, bytes));
    }
    PAGE_ART.iter().chain(EXTRA_ART.iter()).find(|(n, _)| *n == name).copied()
}

/// The embedded extra image (welcome hero, About header or a spot illustration), if imported.
pub fn extra(name: &str) -> Option<&'static str> {
    EXTRA_ART.iter().find(|(n, _)| *n == name).map(|(n, _)| *n)
}

/// The embedded art for a page title, if the page has one and it was imported.
pub fn art_for_title(title: &str) -> Option<&'static str> {
    let name = art_name(title)?;
    embedded(name).map(|(n, _)| n)
}

// ---------------------------------------------------------------------------------------------
// Lazy decoding and texture cache
// ---------------------------------------------------------------------------------------------

struct Loader {
    tx: Option<Sender<(&'static str, Option<ColorImage>)>>,
    rx: Option<Receiver<(&'static str, Option<ColorImage>)>>,
    jobs: Option<Sender<(&'static str, &'static [u8])>>,
    requested: HashSet<&'static str>,
    failed: HashSet<&'static str>,
    textures: HashMap<&'static str, TextureHandle>,
}

static LOADER: OnceLock<Mutex<Loader>> = OnceLock::new();

fn loader() -> &'static Mutex<Loader> {
    LOADER.get_or_init(|| {
        Mutex::new(Loader { tx: None, rx: None, jobs: None, requested: HashSet::new(), failed: HashSet::new(), textures: HashMap::new() })
    })
}

/// Baked light fill in page illustrations (`#f3f3f3`). Matched with a small tolerance so WebP
/// edges still count as background.
const ART_BG_RGB: [u8; 3] = [243, 243, 243];
const ART_BG_TOL: i16 = 18;

fn near_art_bg(c: Color32) -> bool {
    if c.a() == 0 {
        return false;
    }
    let dr = (i16::from(c.r()) - i16::from(ART_BG_RGB[0])).abs();
    let dg = (i16::from(c.g()) - i16::from(ART_BG_RGB[1])).abs();
    let db = (i16::from(c.b()) - i16::from(ART_BG_RGB[2])).abs();
    dr <= ART_BG_TOL && dg <= ART_BG_TOL && db <= ART_BG_TOL
}

/// Flood-fills from the image edges: near-`#f3f3f3` background becomes transparent so a dark
/// banner fill shows through. Light mode still looks the same because the banner behind is
/// `ART_BG`. Interior art that happens to use a similar grey is left alone.
pub(crate) fn key_out_art_bg(img: &mut ColorImage) {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return;
    }
    let mut seen = vec![false; w * h];
    let mut stack: Vec<(usize, usize)> = Vec::with_capacity(w * 2 + h * 2);
    for x in 0..w {
        stack.push((x, 0));
        if h > 1 {
            stack.push((x, h - 1));
        }
    }
    for y in 1..h.saturating_sub(1) {
        stack.push((0, y));
        if w > 1 {
            stack.push((w - 1, y));
        }
    }
    let pixels = img.pixels_mut();
    while let Some((x, y)) = stack.pop() {
        let i = y * w + x;
        if seen[i] {
            continue;
        }
        seen[i] = true;
        if !near_art_bg(pixels[i]) {
            continue;
        }
        pixels[i] = Color32::TRANSPARENT;
        if x > 0 {
            stack.push((x - 1, y));
        }
        if x + 1 < w {
            stack.push((x + 1, y));
        }
        if y > 0 {
            stack.push((x, y - 1));
        }
        if y + 1 < h {
            stack.push((x, y + 1));
        }
    }
}

/// Largest texture we keep in GPU/RAM for page art. Banners draw at ≤140 pt high (~280 px at 2×);
/// how-to panels are 16:9 across the content width. Full 1536×512 RGBA is ~3 MiB each and was a
/// large share of the ~390 MiB working set once several pages had been opened.
const MAX_TEX_W: u32 = 1024;
const MAX_TEX_H: u32 = 540;

fn decode(bytes: &[u8]) -> Option<([usize; 2], ColorImage)> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    // Guard against a corrupt or unexpectedly large asset.
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let img = if w > MAX_TEX_W || h > MAX_TEX_H {
        let scale = (MAX_TEX_W as f32 / w as f32).min(MAX_TEX_H as f32 / h as f32);
        let nw = ((w as f32) * scale).round().max(1.0) as u32;
        let nh = ((h as f32) * scale).round().max(1.0) as u32;
        image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let (w, h) = img.dimensions();
    let size = [w as usize, h as usize];
    let mut color = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    key_out_art_bg(&mut color);
    Some((size, color))
}

impl Loader {
    /// Starts the decoder thread on first use.
    fn start(&mut self, ctx: &egui::Context) {
        if self.jobs.is_some() {
            return;
        }
        let (job_tx, job_rx) = channel::<(&'static str, &'static [u8])>();
        let (done_tx, done_rx) = channel();
        self.tx = Some(done_tx.clone());
        self.rx = Some(done_rx);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("procwell-art".into()).spawn(move || {
            while let Ok((name, bytes)) = job_rx.recv() {
                let img = decode(bytes).map(|(_, img)| img);
                if done_tx.send((name, img)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        if spawned.is_ok() {
            self.jobs = Some(job_tx);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        while let Ok((name, img)) = rx.try_recv() {
            match img {
                Some(img) => {
                    let tex = ctx.load_texture(format!("page-art-{name}"), img, TextureOptions::LINEAR);
                    self.textures.insert(name, tex);
                }
                None => {
                    self.failed.insert(name);
                }
            }
        }
    }
}

/// Texture for an embedded image: returns it if ready, otherwise queues decoding and returns None.
fn texture(ctx: &egui::Context, name: &'static str) -> Option<TextureHandle> {
    let mut l = loader().lock().ok()?;
    l.poll(ctx);
    if let Some(t) = l.textures.get(name) {
        return Some(t.clone());
    }
    if l.failed.contains(name) {
        return None;
    }
    if !l.requested.contains(name) {
        l.start(ctx);
        if let (Some(jobs), Some((_, bytes))) = (&l.jobs, embedded(name)) {
            if jobs.send((name, bytes)).is_ok() {
                l.requested.insert(name);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------

/// Banner height in points for the visible page size, or None when the banner should collapse to
/// the plain header so it never hides the page data.
pub fn banner_height(width: f32, visible_height: f32) -> Option<f32> {
    if visible_height < 400.0 || width < 420.0 {
        return None;
    }
    let h: f32 = if visible_height < 560.0 {
        84.0
    } else if visible_height < 760.0 {
        112.0
    } else {
        140.0
    };
    // Keep the banner from getting too thin on very wide windows or too tall on narrow ones.
    Some(h.min(width / 4.0).max(72.0))
}

/// Where the illustration is drawn and which part of it is visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Screen rectangle the (visible part of the) image is drawn in.
    pub dest: Rect,
    /// Texture coordinates of `dest`.
    pub uv: Rect,
}

/// Fits a 3:1 illustration into the banner: scaled to the banner height and aligned to the right,
/// so the artwork (on the right of the image) is always fully visible. When the scaled image is
/// wider than the banner, the empty left part is cropped.
pub fn place(banner: Rect, image: Vec2) -> Placement {
    let scale = banner.height() / image.y.max(1.0);
    let w = image.x * scale;
    if w <= banner.width() {
        let dest = Rect::from_min_max(pos2(banner.right() - w, banner.top()), banner.right_bottom());
        Placement { dest, uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) }
    } else {
        let crop = 1.0 - banner.width() / w;
        Placement { dest: banner, uv: Rect::from_min_max(pos2(crop, 0.0), pos2(1.0, 1.0)) }
    }
}

/// Share of the image width, from the left, that is empty background in every illustration.
const EMPTY_LEFT: f32 = 0.50;

/// Draws the banner for `title` if the page has art and there is room. Returns false when the
/// caller should draw the plain header instead.
pub fn banner(ui: &mut Ui, title: &str, subtitle: &str, right: &mut dyn FnMut(&mut Ui)) -> bool {
    let Some(name) = art_for_title(title) else { return false };
    let width = ui.available_width();
    let visible_h = ui.clip_rect().height();
    let Some(height) = banner_height(width, visible_h) else { return false };
    let ctx = ui.ctx().clone();
    let tex = texture(&ctx, name);
    // Decode failed: keep the plain header.
    if tex.is_none() && loader().lock().map(|l| l.failed.contains(name)).unwrap_or(false) {
        return false;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let radius = CornerRadius::same(12);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let banner_fill = if theme::is_light() { theme::ART_BG() } else { theme::CARD() };
    painter.rect_filled(rect, radius, banner_fill);

    let mut art_left = rect.left() + rect.width() * EMPTY_LEFT;
    if let Some(tex) = &tex {
        let size = tex.resolution_vec2();
        let p = place(rect, size);
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(p.dest, p.uv, Color32::WHITE); // lint-colors: allow texture multiply
        painter.add(egui::Shape::mesh(mesh));
        let scale = rect.height() / size.y.max(1.0);
        art_left = p.dest.right() - size.x * scale * (1.0 - EMPTY_LEFT);
    }
    // The image is rectangular, so cover the four corners outside the rounded outline with the
    // page background.
    let bg = theme::BG();
    let cr = 12.0;
    for (corner, centre, start) in [
        (rect.left_top(), pos2(rect.left() + cr, rect.top() + cr), 180.0_f32),
        (rect.right_top(), pos2(rect.right() - cr, rect.top() + cr), 270.0),
        (rect.right_bottom(), pos2(rect.right() - cr, rect.bottom() - cr), 0.0),
        (rect.left_bottom(), pos2(rect.left() + cr, rect.bottom() - cr), 90.0),
    ] {
        let mut pts = vec![corner];
        for i in 0..=8 {
            let a = (start + 90.0 * i as f32 / 8.0).to_radians();
            pts.push(pos2(centre.x + cr * a.cos(), centre.y + cr * a.sin()));
        }
        painter.add(egui::Shape::convex_polygon(pts, bg, Stroke::NONE));
    }
    painter.rect_stroke(rect, radius, Stroke::new(1.0_f32, theme::BORDER()), egui::StrokeKind::Inside);

    let text_color = if theme::is_light() { theme::ART_TEXT() } else { theme::TEXT() };
    let muted = if theme::is_light() { theme::ART_MUTE() } else { theme::MUTED() };
    let pad = 20.0;
    let text_w = (art_left - rect.left() - pad * 1.5).max(120.0);
    let compact = height < 100.0;
    let left = rect.left() + pad;

    // Lay out title, subtitle and buttons, and centre the block vertically.
    let title_galley = painter.layout(title.to_owned(), FontId::new(theme::PAGE_TITLE, semibold_family()), text_color, text_w);
    let sub_galley = if subtitle.is_empty() {
        None
    } else {
        Some(painter.layout(subtitle.to_owned(), FontId::proportional(theme::BODY), muted, text_w))
    };
    let mut block_h = title_galley.size().y + sub_galley.as_ref().map_or(0.0, |g| g.size().y + 3.0);
    let buttons_h = 28.0;
    // Page buttons always go on their own row under the banner: inside it they ran over the
    // artwork on pages with several buttons (Patches, Software) at 1024 pt.
    let buttons_inline = false;
    let _ = (buttons_h, compact);
    if buttons_inline {
        block_h += buttons_h + 10.0;
    }
    let mut y = rect.center().y - block_h / 2.0;
    painter.galley(pos2(left, y), title_galley.clone(), text_color);
    y += title_galley.size().y;
    if let Some(g) = sub_galley {
        y += 3.0;
        let gh = g.size().y;
        painter.galley(pos2(left, y), g, muted);
        y += gh;
    }
    if buttons_inline {
        y += 10.0;
        let brow = Rect::from_min_size(pos2(left, y), vec2(text_w, buttons_h));
        buttons(ui, brow, right);
        ui.add_space(8.0);
    } else {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if how_it_works_button(ui) {
                request_explain(ui);
            }
            right(ui);
        });
        ui.add_space(6.0);
    }
    true
}

fn buttons(ui: &mut Ui, row: Rect, right: &mut dyn FnMut(&mut Ui)) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    if how_it_works_button(&mut child) {
        request_explain(&mut child);
    }
    right(&mut child);
}

// ---------------------------------------------------------------------------------------------
// Spot illustrations, welcome screen and About dialog (v0.15.0)
// ---------------------------------------------------------------------------------------------

/// Draws a square spot illustration centred in the available width. Returns false (and draws
/// nothing) when the image was not imported or failed to decode, so callers keep their text.
pub fn spot(ui: &mut Ui, name: &str, size: f32) -> bool {
    let Some(name) = extra(name) else { return false };
    let ctx = ui.ctx().clone();
    let tex = texture(&ctx, name);
    if tex.is_none() && loader().lock().map(|l| l.failed.contains(name)).unwrap_or(false) {
        return false;
    }
    let size = size.min(ui.available_width()).max(32.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        if let Some(tex) = tex {
            egui::Image::new(&tex).paint_at(ui, rect);
        }
    });
    true
}

/// A centred state message with a spot illustration above it (empty, loading, error...).
pub fn state_block(ui: &mut Ui, name: &str, title: &str, detail: &str) {
    ui.add_space(6.0);
    spot(ui, name, 132.0);
    ui.vertical_centered(|ui| {
        if !title.is_empty() {
            ui.label(egui::RichText::new(title).size(15.0).family(semibold_family()).color(theme::TEXT()));
        }
        if !detail.is_empty() {
            ui.label(theme::muted(detail));
        }
    });
    ui.add_space(6.0);
}

/// Draws an extra image fitted inside `rect` (kept centred, aspect preserved), if it is ready.
fn paint_extra(ui: &Ui, name: &str, rect: Rect) -> bool {
    let Some(name) = extra(name) else { return false };
    let Some(tex) = texture(ui.ctx(), name) else { return false };
    let size = tex.resolution_vec2();
    let scale = (rect.width() / size.x.max(1.0)).min(rect.height() / size.y.max(1.0));
    let fitted = Rect::from_center_size(rect.center(), size * scale);
    egui::Image::new(&tex).paint_at(ui, fitted);
    true
}

#[derive(Default, Clone)]
struct WelcomeState {
    checked: bool,
    open: bool,
}

fn welcome_path() -> std::path::PathBuf {
    crate::cmd::app_config_dir().join("welcome.txt")
}

/// Shows the first-run welcome screen once. It can be skipped, and reopened from the Guide page.
/// Does nothing while screenshots are being taken.
pub fn welcome_window(ctx: &egui::Context) {
    let id = egui::Id::unique("procwell-welcome-state");
    let mut st: WelcomeState = ctx.data(|d| d.get_temp::<WelcomeState>(id)).unwrap_or_default();
    if !st.checked {
        st.checked = true;
        // Screenshots skip the welcome screen unless TOOLBOX_WELCOME=1 asks for it (review only).
        let shots = std::env::var_os("TOOLBOX_SHOT_DIR").is_some() && std::env::var_os("TOOLBOX_WELCOME").is_none();
        st.open = !shots && !welcome_path().exists();
    }
    if ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("procwell-welcome-reopen"))).unwrap_or(false) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("procwell-welcome-reopen"), false));
        st.open = true;
    }
    if st.open {
        let screen = ctx.content_rect();
        let w = (screen.width() - 48.0).clamp(320.0, 720.0);
        let mut close = false;
        egui::Window::new("Welcome to Procwell")
            .id(egui::Id::unique("procwell-welcome"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::new()
                    .fill(theme::CARD())
                    .stroke(Stroke::new(1.0_f32, theme::BORDER()))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(egui::Margin::same(0))
                    .shadow(theme::card_shadow()),
            )
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                let hero_h = (w * 9.0 / 16.0).min(screen.height() * 0.45);
                let (hero, _) = ui.allocate_exact_size(vec2(w, hero_h), Sense::hover());
                let hero_bg = if theme::is_light() { theme::ART_BG() } else { theme::SOFT() };
                ui.painter().rect_filled(hero, CornerRadius { nw: 16, ne: 16, sw: 0, se: 0 }, hero_bg);
                if !paint_extra(ui, "welcome-hero", hero) {
                    // No hero imported yet: show the app logo instead.
                    let logo = Rect::from_center_size(hero.center(), Vec2::splat((hero_h * 0.55).min(180.0)));
                    let tex =
                        ui.ctx().data(|d| d.get_temp::<TextureHandle>(egui::Id::unique("procwell-welcome-logo"))).unwrap_or_else(|| {
                            let img = ColorImage::from_rgba_unmultiplied([128, 128], crate::ICON_RGBA);
                            let t = ui.ctx().load_texture("welcome-logo", img, TextureOptions::LINEAR);
                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("procwell-welcome-logo"), t.clone()));
                            t
                        });
                    egui::Image::new(&tex).paint_at(ui, logo);
                }
                egui::Frame::new().inner_margin(egui::Margin::symmetric(28, 22)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(
                        egui::RichText::new("Welcome to Procwell").size(theme::PAGE_TITLE).family(semibold_family()).color(theme::TEXT()),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Know exactly what's running on your PC, and fix it safely. \
                             Tell lookalike processes apart, see what's eating your disk, and undo any cleanup.",
                        )
                        .size(theme::BODY)
                        .color(theme::MUTED()),
                    );
                    ui.add_space(6.0);
                    for (icon, text) in [
                        (crate::icons::SQUARES_FOUR, "Dashboard, processes, memory and disk usage at a glance"),
                        (crate::icons::SHIELD_CHECK, "Security checks and self-healing that only suggest safe fixes"),
                        (crate::icons::CHAT_CIRCLE_DOTS, "Optional Chat with a model you choose; Ollama on this PC preferred"),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(icon).size(theme::SECTION).color(theme::ACCENT()));
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new(text).size(13.5).color(theme::TEXT()));
                        });
                    }
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.set_max_height(36.0);
                        if theme::primary_button(ui, true, "Get started").clicked() {
                            close = true;
                        }
                        if ui.button("Skip").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if close {
            st.open = false;
            let path = welcome_path();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, b"1\n");
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, st));
}

/// Asks for the welcome screen to open again (Guide page button).
pub fn reopen_welcome(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("procwell-welcome-reopen"), true));
}

/// Asks for the About dialog to open (Guide page button).
pub fn open_about(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("procwell-about-open"), true));
}

/// The About dialog: About illustration, version, and credits for the generated images.
pub fn about_window(ctx: &egui::Context) {
    let id = egui::Id::unique("procwell-about-open");
    let mut open = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if std::env::var_os("TOOLBOX_ABOUT").is_some()
        && !ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("procwell-about-forced"))).unwrap_or(false)
    {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("procwell-about-forced"), true));
        open = true;
    }
    if !open {
        return;
    }
    let screen = ctx.content_rect();
    let w = (screen.width() - 48.0).clamp(320.0, 560.0);
    let mut close = false;
    egui::Window::new("About Procwell")
        .id(egui::Id::unique("procwell-about"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(
            egui::Frame::new()
                .fill(theme::CARD())
                .stroke(Stroke::new(1.0_f32, theme::BORDER()))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(0))
                .shadow(theme::card_shadow()),
        )
        .show(ctx, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            if extra("about").is_some() {
                let (banner, _) = ui.allocate_exact_size(vec2(w, w / 3.0), Sense::hover());
                let hero_bg = if theme::is_light() { theme::ART_BG() } else { theme::SOFT() };
                ui.painter().rect_filled(banner, CornerRadius { nw: 16, ne: 16, sw: 0, se: 0 }, hero_bg);
                paint_extra(ui, "about", banner);
            }
            egui::Frame::new().inner_margin(egui::Margin::symmetric(28, 22)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Procwell").size(24.0).family(semibold_family()).color(theme::TEXT()));
                    ui.label(egui::RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).size(13.0).color(theme::MUTED()));
                });
                ui.label(
                    egui::RichText::new(
                        "Know what's running on your Windows PC, and fix it safely. Formerly Process Manager, Local AI PC Manager and Windows Toolbox.",
                    )
                    .size(13.5)
                    .color(theme::MUTED()),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Illustrations and app icon generated with ChatGPT (GPT-6.3 Astra).")
                        .size(13.0)
                        .color(theme::TEXT()),
                );
                ui.label(
                    egui::RichText::new("Fonts: Inter and JetBrains Mono (SIL Open Font License 1.1). Icons: Phosphor (MIT).")
                        .size(12.5)
                        .color(theme::MUTED()),
                );
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.set_max_height(36.0);
                    if theme::primary_button(ui, true, "Close").clicked() {
                        close = true;
                    }
                });
            });
        });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, open));
}

/// A small spot illustration placed inline before a notice text. Draws nothing when not imported.
pub fn spot_inline(ui: &mut Ui, name: &str, size: f32) -> bool {
    let Some(name) = extra(name) else { return false };
    let Some(tex) = texture(ui.ctx(), name) else {
        // Reserve no space until decoded; the notice text stays where it is.
        return false;
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    egui::Image::new(&tex).paint_at(ui, rect);
    true
}

/// The "How it works" illustration for a page title (the Guide calls Startup entries "Autoruns"), if imported.
fn howto_for_title(title: &str) -> Option<&'static str> {
    let page = match title {
        "Autoruns" | "Startup entries" => "startup",
        other => art_name(other)?,
    };
    HOWTO_ART.iter().any(|(n, _)| *n == page).then(|| howto_key(page)).filter(|k| !k.is_empty())
}

/// Draws the page's "How it works" illustration across the panel width (16:9), decoded lazily on
/// the art thread the first time the panel is opened. Draws nothing when the page has no such image.
pub fn howto_image(ui: &mut Ui, title: &str) {
    let Some(key) = howto_for_title(title) else { return };
    let ctx = ui.ctx().clone();
    let tex = texture(&ctx, key);
    if tex.is_none() && loader().lock().map(|l| l.failed.contains(key)).unwrap_or(false) {
        return;
    }
    let w = ui.available_width();
    if w < 80.0 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(w, (w * 540.0 / 960.0).round()), Sense::hover());
    let radius = CornerRadius::same(8);
    match tex {
        Some(tex) => {
            egui::Image::new(&tex).corner_radius(radius).paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, radius, theme::CARD());
        }
    }
    ui.painter().rect_stroke(rect, radius, Stroke::new(1.0_f32, theme::BORDER()), egui::StrokeKind::Inside);
    ui.add_space(10.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// True when every edge pixel is either transparent or not near the baked light art fill.
    fn edges_free_of_opaque_art_bg(img: &ColorImage) -> bool {
        let w = img.width();
        let h = img.height();
        if w == 0 || h == 0 {
            return true;
        }
        let px = img.pixels();
        let check = |x: usize, y: usize| {
            let c = px[y * w + x];
            c.a() == 0 || !near_art_bg(c)
        };
        (0..w).all(|x| check(x, 0) && check(x, h - 1)) && (0..h).all(|y| check(0, y) && check(w - 1, y))
    }

    #[test]
    fn every_mapped_name_is_a_known_page_file() {
        for t in ["Dashboard", "Guide", "Startup entries", "How models work", "Find file or window"] {
            assert!(art_name(t).is_some(), "{t}");
        }
        assert_eq!(art_name("Feedback & issues"), None);
        assert_eq!(art_name("Guide"), Some("help"));
    }

    #[test]
    fn pages_without_imported_art_have_no_banner() {
        for (name, _) in PAGE_ART {
            assert!(decode_ok(name), "{name} does not decode");
        }
        assert_eq!(art_for_title("Feedback & issues"), None);
    }

    fn decode_ok(name: &str) -> bool {
        // Page art ships at 1536×512 and is downscaled toward display size on decode.
        embedded(name)
            .and_then(|(_, b)| decode(b))
            .is_some_and(|(size, _)| size[0] > 0 && size[1] > 0 && size[0] <= MAX_TEX_W as usize && size[1] <= MAX_TEX_H as usize)
    }

    #[test]
    fn banner_collapses_when_short_or_narrow() {
        assert_eq!(banner_height(900.0, 380.0), None);
        assert_eq!(banner_height(300.0, 900.0), None);
        let small = banner_height(740.0, 559.0).unwrap();
        let big = banner_height(1400.0, 1000.0).unwrap();
        assert!(small < big);
        assert!(small <= 84.0);
    }

    #[test]
    fn howto_illustrations_decode_at_960x540_and_map_from_page_titles() {
        assert_eq!(HOWTO_ART.len(), 12);
        for (page, bytes) in HOWTO_ART {
            let key = howto_key(page);
            assert!(!key.is_empty(), "{page} has no cache key");
            assert_eq!(embedded(key).map(|(k, _)| k), Some(key), "{page}");
            let size = decode(bytes).map(|(size, _)| size);
            // Source is 960×540; under the texture cap that stays as-is.
            assert_eq!(size, Some([960, 540]), "{page} is not 960x540 after decode");
        }
        for title in [
            "Dashboard",
            "Processes",
            "Disk usage",
            "Memory",
            "Autoruns",
            "Startup entries",
            "Security",
            "Services",
            "Event Logs",
            "Scheduled Tasks",
            "Network",
            "Self-healing",
            "Chat with your PC",
        ] {
            assert!(howto_for_title(title).is_some(), "{title} should have a How it works illustration");
        }
        assert_eq!(howto_for_title("Autoruns"), howto_for_title("Startup entries"));
        for title in ["Battery", "Guide", "Feedback & issues"] {
            assert_eq!(howto_for_title(title), None, "{title}");
        }
    }

    #[test]
    fn wide_banner_keeps_art_on_the_right_and_narrow_banner_crops_the_left() {
        let img = vec2(1536.0, 512.0);
        let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 120.0));
        let p = place(wide, img);
        assert_eq!(p.dest.right(), wide.right());
        assert!((p.dest.width() - 360.0).abs() < 0.01);
        assert_eq!(p.uv.left(), 0.0);
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 120.0));
        let p = place(narrow, img);
        assert_eq!(p.dest, narrow);
        assert!((p.uv.left() - (1.0 - 300.0 / 360.0)).abs() < 0.001);
        assert_eq!(p.uv.right(), 1.0);
    }

    #[test]
    fn art_bg_key_out_clears_edge_fill_and_keeps_interior_colour() {
        let bg = Color32::from_rgb(ART_BG_RGB[0], ART_BG_RGB[1], ART_BG_RGB[2]);
        let accent = Color32::from_rgb(0, 120, 212); // lint-colors: allow synthetic art test colour
        let w = 8usize;
        let h = 6usize;
        let mut pixels = vec![bg; w * h];
        // Opaque “drawing” in the middle that must stay.
        for y in 2..4 {
            for x in 3..5 {
                pixels[y * w + x] = accent;
            }
        }
        let mut img = ColorImage::new([w, h], pixels);
        assert!(!edges_free_of_opaque_art_bg(&img));
        key_out_art_bg(&mut img);
        assert!(edges_free_of_opaque_art_bg(&img), "edges must not keep opaque #f3f3f3");
        assert_eq!(img.pixels()[2 * w + 3], accent);
        assert_eq!(img.pixels()[0].a(), 0);
        assert_eq!(img.pixels()[w - 1].a(), 0);
    }

    #[test]
    fn decoded_page_art_has_no_opaque_art_bg_on_edges() {
        for (name, bytes) in PAGE_ART {
            let (_, img) = decode(bytes).unwrap_or_else(|| panic!("{name} should decode"));
            assert!(edges_free_of_opaque_art_bg(&img), "{name}: opaque light fill still on an edge");
        }
    }
}
