//! Remembers the main window's size, position and maximised state between launches.
//! Stored as a small text file in the app's settings folder: `x y width height maximized`.

#![forbid(unsafe_code)]
use std::time::{Duration, Instant};

use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub maximized: bool,
}

fn path() -> std::path::PathBuf {
    crate::cmd::app_config_dir().join("window.txt")
}

pub fn load() -> Option<Placement> {
    let text = std::fs::read_to_string(path()).ok()?;
    let v: Vec<f32> = text.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    if v.len() < 5 {
        return None;
    }
    let p = Placement { x: v[0], y: v[1], w: v[2], h: v[3], maximized: v[4] != 0.0 };
    if !(p.w >= 300.0 && p.h >= 200.0 && p.w < 20000.0 && p.h < 20000.0) {
        return None;
    }
    // Clamp up to the live minimum so an older tiny window.txt cannot bypass min_inner_size.
    let (w, h) = crate::layout::clamp_inner_size(p.w, p.h);
    Some(Placement { w, h, ..p })
}

fn save(p: Placement) {
    let dir = crate::cmd::app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(path(), format!("{} {} {} {} {}\n", p.x, p.y, p.w, p.h, if p.maximized { 1 } else { 0 }));
}

#[derive(Default)]
pub struct Tracker {
    restored: bool,
    last: Option<Placement>,
    saved: Option<Placement>,
    changed_at: Option<Instant>,
}

impl Tracker {
    /// Call every frame. Restores the saved placement once, then saves changes after they settle.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if std::env::var_os("TOOLBOX_SHOT_DIR").is_some() || crate::llm::demo_mode() {
            return;
        }
        if !self.restored {
            self.restored = true;
            if let Some(p) = load() {
                let (w, h) = crate::layout::clamp_inner_size(p.w, p.h);
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(p.x, p.y)));
                if p.maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
                self.saved = Some(Placement { w, h, ..p });
            }
            return;
        }
        let (info_min, outer, inner, maxed, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.outer_rect.is_some() && v.inner_rect.is_some(),
                v.outer_rect,
                v.inner_rect,
                v.maximized.unwrap_or(false),
                v.minimized.unwrap_or(false),
            )
        });
        if !info_min || minimized {
            return;
        }
        let (Some(o), Some(n)) = (outer, inner) else { return };
        let cur = if maxed {
            // Keep the last restored size so un-maximising later returns to it.
            let base = self.last.or(self.saved);
            Placement {
                x: base.map_or(o.min.x, |b| b.x),
                y: base.map_or(o.min.y, |b| b.y),
                w: base.map_or(n.width(), |b| b.w),
                h: base.map_or(n.height(), |b| b.h),
                maximized: true,
            }
        } else {
            let (w, h) = crate::layout::clamp_inner_size(n.width(), n.height());
            Placement { x: o.min.x, y: o.min.y, w, h, maximized: false }
        };
        if !maxed {
            self.last = Some(cur);
        }
        if self.saved != Some(cur) {
            match self.changed_at {
                Some(t) if t.elapsed() > Duration::from_millis(800) => {
                    save(cur);
                    self.saved = Some(cur);
                    self.changed_at = None;
                }
                Some(_) => ctx.request_repaint_after(Duration::from_millis(400)),
                None => {
                    self.changed_at = Some(Instant::now());
                    ctx.request_repaint_after(Duration::from_millis(900));
                }
            }
        }
    }

    /// Saves a pending change when the app closes.
    pub fn flush(&mut self) {
        if self.changed_at.is_some() {
            if let Some(mut c) = self.last.or(self.saved) {
                c.maximized = self.saved.is_some_and(|s| s.maximized);
                save(c);
            }
        }
    }
}
