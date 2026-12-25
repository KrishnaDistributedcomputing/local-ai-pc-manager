//! Fonts, dark theme and the small custom widgets (cards, gauges, charts, bars, pills).

#![forbid(unsafe_code)]
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use eframe::egui::{
    self, epaint, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Id, Margin, Pos2, Rect, RichText,
    Sense, Shadow, Shape, Stroke, TextStyle, Ui, Vec2,
};
use egui_plot::{GridMark, HoverPosition, Line, Plot, PlotPoints};

use crate::procs::Sample;

// ---------------------------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------------------------

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

// ---------------------------------------------------------------------------------------------
// Appearance: Light (default), Dark, or follow Windows (System).
// ---------------------------------------------------------------------------------------------

/// What the user picked. Light is the default on first run and when nothing was saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemePref {
    #[default]
    Light,
    Dark,
    System,
}

impl ThemePref {
    pub const ALL: [ThemePref; 3] = [ThemePref::Light, ThemePref::Dark, ThemePref::System];

    pub fn label(self) -> &'static str {
        match self {
            ThemePref::Light => "Light",
            ThemePref::Dark => "Dark",
            ThemePref::System => "System",
        }
    }

    fn code(self) -> u8 {
        match self {
            ThemePref::Light => 0,
            ThemePref::Dark => 1,
            ThemePref::System => 2,
        }
    }
}

/// Reads a saved preference. Only "light", "dark" or "system" (case-insensitive, trimmed) count;
/// anything else, including an empty file, is treated as unset and gives Light.
pub fn parse_pref(text: Option<&str>) -> ThemePref {
    match text.map(|t| t.trim().trim_start_matches('\u{feff}').trim().to_ascii_lowercase()).as_deref() {
        Some("dark") => ThemePref::Dark,
        Some("system") => ThemePref::System,
        _ => ThemePref::Light,
    }
}

static PREF: AtomicU8 = AtomicU8::new(0);
/// Whether the colours in use are the light ones (resolved from the preference and Windows).
static LIGHT: AtomicBool = AtomicBool::new(true);
/// Last known Windows app theme: true when Windows uses light app colours.
static SYSTEM_LIGHT: AtomicBool = AtomicBool::new(true);

pub fn preference() -> ThemePref {
    match PREF.load(Ordering::Relaxed) {
        1 => ThemePref::Dark,
        2 => ThemePref::System,
        _ => ThemePref::Light,
    }
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

fn resolve(pref: ThemePref, system_light: bool) -> bool {
    match pref {
        ThemePref::Light => true,
        ThemePref::Dark => false,
        ThemePref::System => system_light,
    }
}

/// File that stores the chosen appearance: one word, under %LocalAppData%\Windows Toolbox so it
/// works with MSIX virtualization. The Linux preview uses the preview settings folder.
pub fn appearance_path() -> std::path::PathBuf {
    #[cfg(not(windows))]
    {
        crate::cmd::app_config_dir().join("appearance.txt")
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        if let Some(s) = crate::cmd::known_folder(&FOLDERID_LocalAppData) {
            return std::path::PathBuf::from(s).join("Windows Toolbox").join("appearance.txt");
        }
        std::path::PathBuf::from("appearance.txt")
    }
}

/// Loads the saved preference at start-up. A missing file means Light.
pub fn load_preference() -> ThemePref {
    let text = std::fs::read_to_string(appearance_path()).ok();
    parse_pref(text.as_deref())
}

/// Saves the preference. Called only when the user picks one.
pub fn save_preference(p: ThemePref) -> Result<(), String> {
    crate::agents::write_atomic(&appearance_path(), p.label().to_ascii_lowercase().as_str())
}

/// Sets the preference for this run and applies the colours. Returns true if the colours changed.
pub fn set_preference(ctx: &egui::Context, p: ThemePref) -> bool {
    PREF.store(p.code(), Ordering::Relaxed);
    if let Some(t) = ctx.system_theme() {
        SYSTEM_LIGHT.store(t == egui::Theme::Light, Ordering::Relaxed);
    }
    let light = resolve(p, SYSTEM_LIGHT.load(Ordering::Relaxed));
    let changed = LIGHT.swap(light, Ordering::Relaxed) != light;
    if changed {
        apply_theme(ctx);
    }
    changed
}

/// Called every frame: when the preference is System, follow a change of the Windows theme.
pub fn follow_system(ctx: &egui::Context) {
    if preference() != ThemePref::System {
        return;
    }
    if let Some(t) = ctx.system_theme() {
        let sys = t == egui::Theme::Light;
        if SYSTEM_LIGHT.swap(sys, Ordering::Relaxed) != sys && LIGHT.swap(sys, Ordering::Relaxed) != sys {
            apply_theme(ctx);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Text size (accessibility): Small, Default or Large, applied with egui's zoom factor.
// ---------------------------------------------------------------------------------------------

/// Text size choices shown in the sidebar under Appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    Small,
    Default,
    Large,
}

impl TextSize {
    pub const ALL: [TextSize; 3] = [TextSize::Small, TextSize::Default, TextSize::Large];

    pub fn label(self) -> &'static str {
        match self {
            TextSize::Small => "Small",
            TextSize::Default => "Default",
            TextSize::Large => "Large",
        }
    }

    /// egui zoom factor for this size. Default keeps the designed sizes (body text 14.5 px).
    pub fn zoom(self) -> f32 {
        match self {
            TextSize::Small => 0.9,
            TextSize::Default => 1.0,
            TextSize::Large => 1.25,
        }
    }

    fn code(self) -> u8 {
        match self {
            TextSize::Small => 1,
            TextSize::Default => 0,
            TextSize::Large => 2,
        }
    }
}

/// Reads a saved text size. Only "small", "default" or "large" count; anything else is Default.
pub fn parse_text_size(text: Option<&str>) -> TextSize {
    match text.map(|t| t.trim().trim_start_matches('\u{feff}').trim().to_ascii_lowercase()).as_deref() {
        Some("small") => TextSize::Small,
        Some("large") => TextSize::Large,
        _ => TextSize::Default,
    }
}

static TEXT_SIZE: AtomicU8 = AtomicU8::new(0);

pub fn text_size() -> TextSize {
    match TEXT_SIZE.load(Ordering::Relaxed) {
        1 => TextSize::Small,
        2 => TextSize::Large,
        _ => TextSize::Default,
    }
}

/// File that stores the chosen text size, next to appearance.txt.
pub fn text_size_path() -> std::path::PathBuf {
    appearance_path().with_file_name("text-size.txt")
}

pub fn load_text_size() -> TextSize {
    let text = std::fs::read_to_string(text_size_path()).ok();
    parse_text_size(text.as_deref())
}

pub fn save_text_size(t: TextSize) -> Result<(), String> {
    crate::agents::write_atomic(&text_size_path(), t.label().to_ascii_lowercase().as_str())
}

/// Sets the text size for this run and applies the zoom.
pub fn set_text_size(ctx: &egui::Context, t: TextSize) {
    TEXT_SIZE.store(t.code(), Ordering::Relaxed);
    ctx.set_zoom_factor(t.zoom());
}

macro_rules! palette {
    ($($name:ident = $dark:expr, $light:expr;)*) => {
        $(
            #[doc = concat!("Palette colour ", stringify!($name), " for the theme in use.")]
            #[allow(non_snake_case)]
            pub fn $name() -> Color32 {
                let (d, l) = ($dark, $light);
                let (r, g, b) = if is_light() { l } else { d };
                Color32::from_rgb(r, g, b)
            }
        )*
    };
}

palette! {
    BG = (15, 17, 21), (243, 243, 243);
    SIDEBAR = (19, 22, 27), (249, 249, 249);
    CARD = (23, 26, 33), (255, 255, 255);
    CARD_HOVER = (30, 34, 43), (236, 239, 245);
    BORDER = (36, 41, 52), (229, 229, 229);
    TRACK = (38, 43, 54), (226, 230, 238);
    TEXT = (232, 234, 240), (24, 28, 36);
    MUTED = (172, 180, 196), (82, 92, 110);
    FAINT = (138, 147, 165), (104, 114, 132);
    ACCENT = (96, 165, 250), (0, 95, 184);
    TEAL = (45, 212, 191), (13, 148, 136);
    GREEN = (52, 211, 153), (4, 130, 92);
    AMBER = (251, 191, 36), (166, 108, 0);
    RED = (248, 113, 113), (206, 38, 38);
    VIOLET = (167, 139, 250), (116, 64, 222);
}

/// White on dark cards; the normal text colour in light mode (white would vanish).
pub fn strong_text() -> Color32 {
    if is_light() {
        TEXT()
    } else {
        Color32::WHITE
    }
}

/// A fixed dark-theme colour used as a surface, mapped to its light equivalent in light mode.
pub fn surface(dark: [u8; 3], light: [u8; 3]) -> Color32 {
    let [r, g, b] = if is_light() { light } else { dark };
    Color32::from_rgb(r, g, b)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Green below ~55%, blending to amber by ~70%, to red from ~80% to ~90%.
pub fn level_color(frac: f32) -> Color32 {
    if frac < 0.75 {
        ACCENT()
    } else if frac < 0.90 {
        AMBER()
    } else {
        RED()
    }
}

// ---------------------------------------------------------------------------------------------
// Fonts and theme
// ---------------------------------------------------------------------------------------------

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const INTER_REGULAR_TABULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular-Tabular.ttf");
const INTER_SEMIBOLD_TABULAR: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold-Tabular.ttf");
const MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf");
const PHOSPHOR: &[u8] = include_bytes!("../assets/fonts/Phosphor.ttf");

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Inter with tabular (even-width) digits, for numbers.
pub fn tabular_family() -> FontFamily {
    FontFamily::Name("tabular".into())
}

/// Semibold Inter with tabular digits, for emphasised numbers.
pub fn tabular_semibold_family() -> FontFamily {
    FontFamily::Name("tabular-semibold".into())
}

fn load_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let insert = |fonts: &mut FontDefinitions, name: &str, data: FontData| {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    };
    insert(&mut fonts, "inter", FontData::from_static(INTER_REGULAR));
    insert(&mut fonts, "inter-semibold", FontData::from_static(INTER_SEMIBOLD));
    insert(&mut fonts, "inter-tabular", FontData::from_static(INTER_REGULAR_TABULAR));
    insert(&mut fonts, "inter-semibold-tabular", FontData::from_static(INTER_SEMIBOLD_TABULAR));
    insert(&mut fonts, "jetbrains-mono", FontData::from_static(MONO_MEDIUM));
    fonts.font_data.insert("phosphor".to_owned(), Arc::new(FontData::from_static(PHOSPHOR)));

    let default_prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let default_mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let with =
        |first: &[&str], rest: &[String]| -> Vec<String> { first.iter().map(|s| (*s).to_owned()).chain(rest.iter().cloned()).collect() };
    fonts.families.insert(FontFamily::Proportional, with(&["inter", "phosphor"], &default_prop));
    fonts.families.insert(semibold_family(), with(&["inter-semibold", "phosphor"], &default_prop));
    fonts.families.insert(tabular_family(), with(&["inter-tabular", "phosphor"], &default_prop));
    fonts.families.insert(tabular_semibold_family(), with(&["inter-semibold-tabular", "phosphor"], &default_prop));
    fonts.families.insert(FontFamily::Monospace, with(&["jetbrains-mono", "phosphor"], &default_mono));
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context) {
    load_fonts(ctx);

    let light = is_light();
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = BG();
    v.window_fill = CARD();
    v.extreme_bg_color = surface([12, 14, 18], [255, 255, 255]);
    v.faint_bg_color = surface([22, 25, 32], [247, 248, 250]);
    v.code.bg_color = TRACK();
    v.window_stroke = Stroke::new(1.0_f32, BORDER());
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(if light { 40 } else { 140 }) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if light { 36 } else { 120 }) };
    v.selection.bg_fill = ACCENT().gamma_multiply(0.22);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT());
    v.hyperlink_color = ACCENT();
    v.override_text_color = Some(TEXT());
    // Disabled controls stay legible (egui's default 0.5 made labels near-invisible on the dark cards).
    v.disabled_alpha = 0.8;
    // egui_extras 0.38 tables ignore item_spacing and pad cells with `table.cell_margin` instead;
    // 8 px top/bottom reproduces the 0.31 row pitch (row height + 16).
    v.table.cell_margin = Margin::symmetric(6, 9);
    let r = CornerRadius::same(6);
    v.widgets.noninteractive.bg_fill = CARD();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER());
    v.widgets.noninteractive.corner_radius = r;
    for (w, fill) in [
        (&mut v.widgets.inactive, surface([34, 39, 50], [251, 251, 251])),
        (&mut v.widgets.hovered, surface([44, 51, 66], [245, 245, 245])),
        (&mut v.widgets.active, ACCENT().gamma_multiply(0.45)),
        (&mut v.widgets.open, surface([44, 51, 66], [245, 245, 245])),
    ] {
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.corner_radius = r;
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT().gamma_multiply(0.55));
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT());
    // Widget text (checkbox and radio labels, collapsing headers, buttons) takes its colour from
    // these strokes, not from override_text_color. egui's defaults are mid-grey, which read as
    // "disabled" on the dark cards.
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, surface([214, 219, 230], [45, 52, 66]));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT());
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, surface([52, 58, 72], [209, 209, 209]));
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, if light { Color32::BLACK } else { Color32::WHITE });
    v.widgets.active.fg_stroke = Stroke::new(2.0_f32, if light { Color32::BLACK } else { Color32::WHITE });
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT());
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.expansion = 0.0;
    ctx.set_visuals(v);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(14.0, 8.0);
        s.spacing.interact_size = Vec2::new(40.0, 34.0);
        s.spacing.window_margin = Margin::same(16);
        // Floating scroll bars overlay the content instead of taking width, so a vertical bar
        // does not make the page slightly too wide and show a needless horizontal bar.
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.bar_inner_margin = 2.0;
        s.spacing.scroll.bar_outer_margin = 2.0;
        // No fade-out gradient at the bottom/top edge of scrolling pages: it made the last rows look cut off.
        s.spacing.scroll.fade = egui::style::ScrollFadeStyle { strength: 0.0, size: 0.0 };
        s.interaction.selectable_labels = false;
        let f = |size: f32| FontId::new(size, FontFamily::Proportional);
        s.text_styles.insert(TextStyle::Heading, FontId::new(26.0, semibold_family()));
        s.text_styles.insert(TextStyle::Body, f(14.5));
        s.text_styles.insert(TextStyle::Button, f(14.0));
        s.text_styles.insert(TextStyle::Small, f(12.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

// ---------------------------------------------------------------------------------------------
// Text helpers
// ---------------------------------------------------------------------------------------------

/// Semibold body text.
pub fn semi(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).family(semibold_family())
}

/// Section header: 16 px semibold.
pub fn h2(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).family(semibold_family()).size(16.0)
}

/// Body text in the muted colour.
pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(MUTED())
}

/// Caption: 12 px muted.
pub fn caption(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).size(12.0).color(MUTED())
}

/// Normal body text in the full text colour (for labels that must always be easy to read).
pub fn ink(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(TEXT())
}

/// Tabular numbers (PIDs, sizes, rates) in the main UI font with even-width digits.
pub fn num(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).family(tabular_family()).size(13.0)
}

/// Space kept to the right of numbers for a short unit, so numbers in a column line up.
const UNIT_SLOT: f32 = 34.0;

const UNITS: [&str; 14] = ["B", "KB", "MB", "GB", "TB", "B/s", "KB/s", "MB/s", "GB/s", "%", "ms", "s", "W", "Wh"];

/// Splits a formatted measurement into its number and unit: "28.3 GB" -> ("28.3", " GB").
/// Text without a known unit is returned unchanged with an empty unit.
pub fn split_value_unit(text: &str) -> (&str, &str) {
    let t = text.trim_end();
    if let Some(v) = t.strip_suffix('%') {
        if v.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return (&t[..v.len()], &t[v.len()..]);
        }
    }
    if let Some(i) = t.rfind(' ') {
        let unit = &t[i + 1..];
        let value = &t[..i];
        if UNITS.contains(&unit) && value.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return (value, &t[i..]);
        }
    }
    (t, "")
}

fn unit_size(size: f32) -> f32 {
    (size * 0.62).max(11.0).min(size - 1.0)
}

/// Layout job for a value with its unit smaller and muted. Units are only split off when the
/// whole text is a single measurement; compound text such as "3 GB of 8 GB" is left as is.
pub fn value_job(text: &str, size: f32, strong: bool, color: Color32) -> egui::text::LayoutJob {
    let (value, unit) = split_value_unit(text);
    let fam = if strong { tabular_semibold_family() } else { tabular_family() };
    let mut job = egui::text::LayoutJob::default();
    job.append(value, 0.0, egui::TextFormat { font_id: FontId::new(size, fam.clone()), color, ..Default::default() });
    if !unit.is_empty() {
        job.append(unit, 1.0, egui::TextFormat { font_id: FontId::new(unit_size(size), fam), color: MUTED(), ..Default::default() });
    }
    job
}

/// A value in the main font with tabular digits and its unit smaller and muted beside it.
pub fn value_label(ui: &mut Ui, text: &str, size: f32, strong: bool, color: Color32) -> egui::Response {
    ui.label(value_job(text, size, strong, color))
}

/// A table cell with a number: right-aligned, tabular digits, unit smaller and muted.
pub fn num_cell(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    let text = text.into();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(6.0);
        ui.label(value_job(&text, 13.0, false, color));
    });
}

/// Paints a value with its unit, with the number ending at right_number. Returns the number width.
pub fn paint_value_right(p: &egui::Painter, right_number: f32, cy: f32, text: &str, size: f32, strong: bool, color: Color32) -> f32 {
    let (value, unit) = split_value_unit(text);
    let fam = if strong { tabular_semibold_family() } else { tabular_family() };
    let vg = p.layout_no_wrap(value.to_owned(), FontId::new(size, fam.clone()), color);
    let vw = vg.size().x;
    p.galley(Pos2::new(right_number - vw, cy - vg.size().y / 2.0), vg, color);
    if !unit.is_empty() {
        let ug = p.layout_no_wrap(unit.trim_start().to_owned(), FontId::new(unit_size(size), fam), MUTED());
        p.galley(Pos2::new(right_number + 3.0, cy - ug.size().y / 2.0 + size * 0.08), ug, MUTED());
    }
    vw
}

/// Width of the unit part of text at size, plus its gap (0 when there is no unit).
pub fn unit_width(p: &egui::Painter, text: &str, size: f32) -> f32 {
    let (_, unit) = split_value_unit(text);
    if unit.is_empty() {
        0.0
    } else {
        p.layout_no_wrap(unit.trim_start().to_owned(), FontId::new(unit_size(size), tabular_family()), MUTED()).size().x + 3.0
    }
}

// ---------------------------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------------------------

/// Soft, low elevation: a hairline and a faint drop, like Windows 11 cards.
pub fn card_shadow() -> Shadow {
    Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(if is_light() { 16 } else { 90 }) }
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(CARD())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(18))
        .shadow(card_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            add(ui)
        })
        .inner
}

/// A card that matches the height of its sibling in the same row (`group`, with `idx` 0 or 1).
pub fn card_eq<R>(ui: &mut Ui, group: &str, idx: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let key = |i: usize| Id::unique((group, i));
    let min_h = (0..2).map(|i| ctx.data(|d| d.get_temp::<f32>(key(i))).unwrap_or(0.0)).fold(0.0_f32, f32::max);
    card(ui, |ui| {
        ui.set_min_height(min_h);
        let out = ui.vertical(add);
        ctx.data_mut(|d| d.insert_temp(key(idx), out.response.rect.height()));
        out.inner
    })
}

/// A tinted notice box (amber for warnings).
pub fn notice<R>(ui: &mut Ui, color: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn page_title(ui: &mut Ui, icon: &str, title: &str, subtitle: &str) {
    page_header(ui, icon, title, subtitle, |_| {});
}

/// Clicked by the How it works button in a page header. App::update consumes this once per frame.
pub fn request_explain(ui: &mut Ui) {
    ui.ctx().data_mut(|d| d.insert_temp(Id::unique("wt_open_explain"), true));
}

pub fn take_explain_request(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(Id::unique("wt_open_explain")).unwrap_or(false))
}

pub fn how_it_works_button(ui: &mut Ui) -> bool {
    let label = format!("{}  How it works", crate::icons::INFO);
    ui.add(egui::Button::new(RichText::new(label).color(TEXT()).size(13.0)).fill(CARD()).stroke(Stroke::new(1.0_f32, BORDER())))
        .on_hover_text("How this page works")
        .clicked()
}

/// A rounded-square tile with an icon glyph, tinted by `color`.
pub fn icon_badge(ui: &mut Ui, icon: &str, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same((size * 0.28) as u8), color.gamma_multiply(0.16));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(size * 0.5), color);
}

/// A capsule label, optionally with a leading icon.
pub fn pill(ui: &mut Ui, icon: Option<&str>, text: &str, color: Color32) {
    let font = FontId::new(12.5, semibold_family());
    let text_galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let icon_galley = icon.map(|i| ui.painter().layout_no_wrap(i.to_owned(), FontId::proportional(14.0), color));
    let icon_w = icon_galley.as_ref().map_or(0.0, |g| g.size().x + 5.0);
    let size = Vec2::new(text_galley.size().x + icon_w + 20.0, 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), color.gamma_multiply(0.16));
    let mut x = rect.left() + 10.0;
    if let Some(g) = icon_galley {
        let w = g.size().x;
        p.galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, color);
        x += w + 5.0;
    }
    p.galley(Pos2::new(x, rect.center().y - text_galley.size().y / 2.0), text_galley, color);
}

// ---------------------------------------------------------------------------------------------
// Gauge, sparkline, bars
// ---------------------------------------------------------------------------------------------

/// 270-degree ring gauge with a gradient arc, round caps, and a value + label in the middle.
pub fn gauge(ui: &mut Ui, id: &str, frac: f32, color: Color32, value: &str, label: &str, size: f32) {
    // Whole percents only: a reading that moves the ring by a pixel must not start a 0.6 s
    // animation (about 36 repaints) every time.
    let frac = (frac.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let frac = ui.ctx().animate_value_with_time(Id::unique(id), frac, 0.4);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    let thickness = (size * 0.105).max(8.0);
    let radius = size * 0.5 - thickness * 0.5 - 2.0;
    let c = rect.center();
    let start = 0.75 * PI;
    let sweep = 1.5 * PI;
    let point = |a: f32| c + Vec2::new(a.cos(), a.sin()) * radius;
    let arc = |f: f32| -> Vec<Pos2> {
        let n = ((110.0 * f).ceil() as usize).max(2);
        (0..=n).map(|i| point(start + sweep * f * (i as f32 / n as f32))).collect()
    };
    painter.add(Shape::line(arc(1.0), Stroke::new(thickness, TRACK())));
    painter.circle_filled(point(start), thickness / 2.0, TRACK());
    painter.circle_filled(point(start + sweep), thickness / 2.0, TRACK());
    if frac > 0.003 {
        let dark = lerp_color(color, surface([20, 24, 32], [255, 255, 255]), 0.45);
        let stroke = epaint::PathStroke::new_uv(thickness, move |_, p| {
            let a = (p - c).angle();
            let t = ((a - start).rem_euclid(TAU) / sweep).clamp(0.0, 1.0);
            lerp_color(dark, color, (t / frac.max(0.01)).clamp(0.0, 1.0))
        });
        painter.add(epaint::PathShape::line(arc(frac), stroke));
        painter.circle_filled(point(start), thickness / 2.0, dark);
        painter.circle_filled(point(start + sweep * frac), thickness / 2.0, color);
    }
    let mut vsize = (size * 0.2).clamp(18.0, 34.0);
    let inner = radius * 1.45;
    let wide = painter.layout_no_wrap(value.to_owned(), FontId::new(vsize, semibold_family()), TEXT()).size().x;
    if wide > inner {
        vsize *= inner / wide;
    }
    painter.text(c + Vec2::new(0.0, -size * 0.02), Align2::CENTER_CENTER, value, FontId::new(vsize, semibold_family()), TEXT());
    painter.text(c + Vec2::new(0.0, size * 0.15), Align2::CENTER_CENTER, label, FontId::proportional(12.0), MUTED());
}

/// A smooth line with a soft gradient fill underneath.
pub fn sparkline(ui: &mut Ui, values: &[f32], max: f32, color: Color32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    if values.len() < 2 {
        return;
    }
    let max = max.max(f32::EPSILON);
    let pad = 3.0;
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            Pos2::new(
                rect.left() + rect.width() * i as f32 / (values.len() - 1) as f32,
                rect.bottom() - pad - (v / max).clamp(0.0, 1.0) * (rect.height() - 2.0 * pad),
            )
        })
        .collect();
    let mut mesh = epaint::Mesh::default();
    let top = color.gamma_multiply(0.34);
    let bottom = Color32::TRANSPARENT;
    for p in &pts {
        mesh.colored_vertex(*p, top);
        mesh.colored_vertex(Pos2::new(p.x, rect.bottom()), bottom);
    }
    for i in 0..pts.len() as u32 - 1 {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(pts, Stroke::new(1.8_f32, color)));
}

/// Horizontal bar-chart row: label, rounded bar, value.
pub fn hbar(ui: &mut Ui, label: &str, frac: f32, value: &str, color: Color32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter_at(rect);
    let label_w = (rect.width() * 0.34).min(190.0);
    let value_w = 92.0;
    let name: String = if label.chars().count() > 22 { label.chars().take(21).collect::<String>() + "…" } else { label.to_owned() };
    p.text(rect.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(14.0), TEXT());
    let bar = Rect::from_min_max(
        Pos2::new(rect.left() + label_w, rect.center().y - 4.0),
        Pos2::new(rect.right() - value_w, rect.center().y + 4.0),
    );
    p.rect_filled(bar, CornerRadius::same(4), TRACK());
    let w = (bar.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 10.0 } else { 0.0 });
    if w > 0.0 {
        let fill = Rect::from_min_size(bar.min, Vec2::new(w, bar.height()));
        p.rect_filled(fill, CornerRadius::same(4), color);
    }
    let uw = unit_width(&p, value, 13.0);
    paint_value_right(&p, rect.right() - uw.max(UNIT_SLOT), rect.center().y, value, 13.0, false, TEXT());
    resp.on_hover_text(label);
}

/// A slim usage bar that fills the current table cell, with the value in mono text on the right.
pub fn usage_bar(ui: &mut Ui, frac: f32, text: &str, color: Color32, strong: bool) {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    let p = ui.painter_at(rect);
    let text_color = if strong { strong_text() } else { TEXT() };
    let (value, _) = split_value_unit(text);
    let vw = p.layout_no_wrap(value.to_owned(), FontId::new(13.0, tabular_family()), text_color).size().x;
    let uw = unit_width(&p, text, 13.0);
    let slot = uw.max(UNIT_SLOT);
    let number_right = rect.right() - slot;
    let bar_right = (number_right - vw - 12.0).max(rect.left() + 24.0);
    paint_value_right(&p, number_right, rect.center().y, text, 13.0, false, text_color);
    let bar = Rect::from_min_max(Pos2::new(rect.left(), rect.center().y - 3.0), Pos2::new(bar_right, rect.center().y + 3.0));
    p.rect_filled(bar, CornerRadius::same(3), TRACK());
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.0 {
        let fill = Rect::from_min_size(bar.min, Vec2::new((bar.width() * frac).max(6.0), bar.height()));
        p.rect_filled(fill, CornerRadius::same(3), color);
    }
}

// ---------------------------------------------------------------------------------------------
// Charts
// ---------------------------------------------------------------------------------------------

pub struct Series {
    pub color: Color32,
    pub y: fn(&Sample) -> f64,
    pub legend: &'static str,
}

/// Rolling 60-second line chart (egui_plot) with a soft filled area, subtle grid and a legend.
pub fn chart(ui: &mut Ui, id: &str, history: &VecDeque<Sample>, height: f32, y_max: f64, series: &[Series], fmt: fn(f64) -> String) {
    ui.horizontal(|ui| {
        for s in series {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(3), s.color);
            ui.label(caption(s.legend));
            ui.add_space(6.0);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(caption(format!("max {}", fmt(y_max))));
        });
    });
    let y_max = y_max.max(1.0);
    let now = history.back().map_or(60.0, |s| f64::from(s.t));
    Frame::new()
        .fill(surface([18, 21, 27], [248, 249, 252]))
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            Plot::new(id.to_owned())
                .height(height)
                .allow_zoom(false)
                .allow_drag(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .allow_double_click_reset(false)
                .show_axes([false, false])
                .show_grid([false, true])
                .show_background(false)
                .set_margin_fraction(Vec2::ZERO)
                .include_x(now - 60.0)
                .include_x(now)
                .include_y(0.0)
                .include_y(y_max)
                .y_grid_spacer(move |_| (1..4).map(|i| GridMark { value: y_max * f64::from(i) / 4.0, step_size: y_max / 4.0 }).collect())
                .cursor_color(if is_light() { Color32::from_black_alpha(60) } else { Color32::from_white_alpha(70) })
                .label_formatter(move |pos| {
                    Some(match pos {
                        HoverPosition::NearDataPoint { plot_name, position, .. } => format!("{plot_name}  {}", fmt(position.y)),
                        HoverPosition::Elsewhere { position } => format!("  {}", fmt(position.y)),
                    })
                })
                .show(ui, |plot| {
                    for s in series {
                        let pts: PlotPoints = history.iter().map(|p| [f64::from(p.t), (s.y)(p)]).collect();
                        plot.line(Line::new(s.legend, pts).color(s.color).width(2.2_f32).fill(0.0_f32).fill_alpha(0.16_f32));
                    }
                });
        });
    ui.horizontal(|ui| {
        ui.label(caption("60 s ago"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(caption("now"));
        });
    });
}

// ---------------------------------------------------------------------------------------------
// Shared bits for the management pages
// ---------------------------------------------------------------------------------------------

/// Page title with controls (for example Refresh) aligned to the right.
pub fn page_header(ui: &mut Ui, icon: &str, title: &str, subtitle: &str, mut right: impl FnMut(&mut Ui)) {
    // v0.15.0: pages with an illustration get a banner with the title on its empty left side.
    if crate::graphics::banner(ui, title, subtitle, &mut right) {
        return;
    }
    let mut stacked = false;
    ui.horizontal(|ui| {
        icon_badge(ui, icon, ACCENT(), 44.0);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.heading(title);
            if !subtitle.is_empty() {
                ui.add(egui::Label::new(muted(subtitle)).wrap());
            }
        });
        // Narrow window: the right-side buttons go on their own row under the title instead of
        // overlapping the subtitle.
        if ui.available_width() >= 520.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                right(ui);
                if how_it_works_button(ui) {
                    request_explain(ui);
                }
            });
            stacked = false;
        } else {
            stacked = true;
        }
    });
    if stacked {
        ui.horizontal_wrapped(|ui| {
            if how_it_works_button(ui) {
                request_explain(ui);
            }
            right(ui);
        });
    }
    ui.add_space(8.0);
}

/// A filled accent button for the main action on a page.
pub fn primary_button(ui: &mut Ui, enabled: bool, text: impl Into<String>) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text.into()).color(Color32::WHITE).family(semibold_family())).fill(if enabled {
            ACCENT().gamma_multiply(0.9)
        } else {
            TRACK()
        }),
    )
}

/// Summary tile: icon, small label, large value and an optional caption.
pub fn stat_tile(ui: &mut Ui, icon: &str, color: Color32, label: &str, value: &str, sub: &str) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            icon_badge(ui, icon, color, 40.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(caption(label));
                ui.add(egui::Label::new(value_job(value, 17.0, true, TEXT())).wrap());
                if !sub.is_empty() {
                    ui.add(egui::Label::new(caption(sub)).wrap());
                }
            });
        });
    });
}

/// Two-column key/value list (muted keys, normal values).
pub fn kv_grid(ui: &mut Ui, id: &str, rows: &[(String, String)]) {
    egui::Grid::new(id).num_columns(2).spacing([24.0, 8.0]).min_col_width(120.0).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(muted(k));
            ui.add(egui::Label::new(RichText::new(v).color(TEXT())).wrap());
            ui.end_row();
        }
    });
}

/// Table header cell (shown as written, in sentence or Title case).
pub fn table_head(ui: &mut Ui, text: &str, right: bool) {
    let t = RichText::new(text).size(11.5).family(semibold_family()).color(MUTED());
    if right {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(t);
        });
    } else {
        ui.label(t);
    }
}

/// A spinner that redraws about twelve times a second. egui's own spinner repaints on every frame
/// (60 per second), which kept a loading page at a steady CPU cost.
pub fn spinner(ui: &mut Ui) {
    let size = ui.style().spacing.interact_size.y;
    spinner_sized(ui, size);
}

/// Same as [`spinner`] with a chosen size in points.
pub fn spinner_sized(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(1000 / crate::pace::SPINNER_FPS));
    let t = crate::pace::spinner_step(ui.input(|i| i.time)) as f64 / crate::pace::SPINNER_FPS as f64;
    let radius = rect.height() / 2.0 - 2.0;
    let start = t * f64::from(TAU);
    let end = start + 240f64.to_radians() * t.sin();
    let points: Vec<Pos2> = (0..=20)
        .map(|i| {
            let a = start + (end - start) * f64::from(i) / 20.0;
            rect.center() + radius * Vec2::new(a.cos() as f32, a.sin() as f32)
        })
        .collect();
    ui.painter().add(egui::Shape::line(points, Stroke::new(3.0_f32, ui.visuals().strong_text_color())));
}

/// Centered spinner with a label, for pages that are still loading.
pub fn loading(ui: &mut Ui, text: &str) {
    card(ui, |ui| {
        // v0.15.0: a spot illustration above the spinner when one was imported.
        crate::graphics::spot(ui, "loading", 104.0);
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                spinner(ui);
                ui.label(muted(text));
            });
        });
    });
}

/// A section header that opens and closes its body. Unlike `egui::CollapsingHeader` there is no
/// animation, so the body is never drawn half-open or clipped, and the label is always full-colour.
/// Returns true when it was clicked this frame.
pub fn disclosure(ui: &mut Ui, open: &mut bool, label: &str) -> bool {
    let arrow = if *open { crate::icons::CARET_DOWN } else { crate::icons::CARET_RIGHT };
    let r = ui
        .add(egui::Button::new(RichText::new(format!("{arrow}  {label}")).color(TEXT()).family(semibold_family()).size(15.0)).frame(false));
    let clicked = r.clicked();
    if clicked {
        *open = !*open;
    }
    clicked
}

/// A destructive action (End process, uninstall, delete): red outline and red text so it stands apart
/// from ordinary buttons. It still opens the usual confirmation.
pub fn danger_button(ui: &mut Ui, enabled: bool, label: &str) -> egui::Response {
    let text = if enabled { RED() } else { FAINT() };
    let b = egui::Button::new(RichText::new(label).color(text).family(semibold_family()))
        .fill(if enabled { RED().gamma_multiply(0.08) } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(1.0_f32, if enabled { RED().gamma_multiply(0.55) } else { BORDER() }));
    ui.add_enabled(enabled, b)
}

/// Lays out `n` items in up to `max_cols` columns, using fewer columns when the
/// window is narrow so that every column is at least `min_col` wide. Items are placed in order,
/// left to right, then on the next row. Replaces `ui.columns` where a fixed column count would
/// squeeze or clip cards on small windows.
pub fn responsive_columns(ui: &mut Ui, max_cols: usize, min_col: f32, n: usize, mut add: impl FnMut(&mut Ui, usize)) {
    if n == 0 {
        return;
    }
    let gap = ui.spacing().item_spacing.x;
    let avail = ui.available_width();
    let fit = (((avail + gap) / (min_col + gap)).floor() as usize).max(1);
    let mut cols = max_cols.min(n).min(fit).max(1);
    // Avoid a last row with a single orphan when the row above is full and n is small.
    if cols == 3 && n == 4 {
        cols = 2;
    }
    let col_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(40.0);
    let mut i = 0;
    while i < n {
        ui.horizontal_top(|ui| {
            for _ in 0..cols {
                if i >= n {
                    break;
                }
                ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(col_w);
                    ui.set_max_width(col_w);
                    add(ui, i);
                });
                i += 1;
            }
        });
        if i < n {
            ui.add_space(ui.spacing().item_spacing.y.max(8.0) - ui.spacing().item_spacing.y);
        }
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn light_is_the_default_when_nothing_is_saved() {
        assert_eq!(ThemePref::default(), ThemePref::Light);
        assert_eq!(parse_pref(None), ThemePref::Light);
        assert_eq!(parse_pref(Some("")), ThemePref::Light);
        assert_eq!(parse_pref(Some("  \n")), ThemePref::Light);
        assert_eq!(parse_pref(Some("blue")), ThemePref::Light);
        assert!(resolve(parse_pref(None), false), "unset preference must resolve to light colours even if Windows is dark");
    }

    #[test]
    fn saved_choice_is_respected() {
        assert_eq!(parse_pref(Some("dark")), ThemePref::Dark);
        assert_eq!(parse_pref(Some("Dark\n")), ThemePref::Dark);
        assert_eq!(parse_pref(Some("\u{feff}dark")), ThemePref::Dark);
        assert_eq!(parse_pref(Some("light")), ThemePref::Light);
        assert_eq!(parse_pref(Some("system")), ThemePref::System);
        assert!(!resolve(ThemePref::Dark, true));
        assert!(resolve(ThemePref::System, true));
        assert!(!resolve(ThemePref::System, false));
        assert!(resolve(ThemePref::Light, false));
    }
}

#[cfg(test)]
mod text_size_tests {
    use super::*;

    #[test]
    fn default_when_nothing_or_garbage_is_saved() {
        assert_eq!(parse_text_size(None), TextSize::Default);
        assert_eq!(parse_text_size(Some("")), TextSize::Default);
        assert_eq!(parse_text_size(Some("huge")), TextSize::Default);
        assert_eq!(TextSize::Default.zoom(), 1.0);
    }

    #[test]
    fn saved_text_size_is_read_back() {
        assert_eq!(parse_text_size(Some("small")), TextSize::Small);
        assert_eq!(parse_text_size(Some(" Large\n")), TextSize::Large);
        assert_eq!(parse_text_size(Some("\u{feff}large")), TextSize::Large);
        for t in TextSize::ALL {
            assert_eq!(parse_text_size(Some(&t.label().to_ascii_lowercase())), t);
        }
        assert!(TextSize::Small.zoom() < 1.0 && TextSize::Large.zoom() > 1.0);
    }
}
