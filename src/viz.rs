//! Layouts for the v0.14.0 graphics: squarified treemap, circle packing for the process bubble
//! map, and easing for smooth transitions. Pure maths, unit-tested; drawing is in `viz_ui`.

#![forbid(unsafe_code)]

/// A rectangle in pixels: left, top, width, height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

fn worst(row: &[f64], side: f64) -> f64 {
    let sum: f64 = row.iter().sum();
    if sum <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let max = row.iter().cloned().fold(0.0, f64::max);
    let min = row.iter().cloned().fold(f64::INFINITY, f64::min);
    let s2 = sum * sum;
    let side2 = side * side;
    (side2 * max / s2).max(s2 / (side2 * min))
}

/// Squarified treemap (Bruls, Huizing, van Wijk). `values` must be sorted largest first and
/// non-negative. Returns one rectangle per value, areas proportional to the values.
pub fn treemap(values: &[f64], bounds: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::new(bounds.x, bounds.y, 0.0, 0.0); values.len()];
    let total: f64 = values.iter().map(|v| v.max(0.0)).sum();
    if total <= 0.0 || bounds.area() <= 0.0 {
        return out;
    }
    let scale = f64::from(bounds.area()) / total;
    let areas: Vec<f64> = values.iter().map(|v| v.max(0.0) * scale).collect();
    let mut free = bounds;
    let mut i = 0;
    while i < areas.len() {
        let side = f64::from(free.w.min(free.h));
        let mut row: Vec<f64> = vec![areas[i]];
        let mut j = i + 1;
        while j < areas.len() {
            let mut next = row.clone();
            next.push(areas[j]);
            if worst(&next, side) <= worst(&row, side) {
                row = next;
                j += 1;
            } else {
                break;
            }
        }
        let row_area: f64 = row.iter().sum();
        if free.w >= free.h {
            // Lay the row as a vertical strip on the left.
            let strip = if free.h > 0.0 { (row_area / f64::from(free.h)) as f32 } else { 0.0 };
            let mut y = free.y;
            for (k, a) in row.iter().enumerate() {
                let h = if strip > 0.0 { (*a as f32) / strip } else { 0.0 };
                out[i + k] = Rect::new(free.x, y, strip, h);
                y += h;
            }
            free = Rect::new(free.x + strip, free.y, (free.w - strip).max(0.0), free.h);
        } else {
            let strip = if free.w > 0.0 { (row_area / f64::from(free.w)) as f32 } else { 0.0 };
            let mut x = free.x;
            for (k, a) in row.iter().enumerate() {
                let w = if strip > 0.0 { (*a as f32) / strip } else { 0.0 };
                out[i + k] = Rect::new(x, free.y, w, strip);
                x += w;
            }
            free = Rect::new(free.x, free.y + strip, free.w, (free.h - strip).max(0.0));
        }
        i = j;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

fn overlaps(a: &Circle, b: &Circle, gap: f32) -> bool {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let d = a.r + b.r + gap;
    dx * dx + dy * dy < d * d - 0.01
}

/// Packs circles (radii sorted largest first) without overlap, spiralling out from the middle.
/// Deterministic, so bubbles do not jump between frames.
pub fn pack_circles(radii: &[f32], gap: f32) -> Vec<Circle> {
    let mut placed: Vec<Circle> = Vec::with_capacity(radii.len());
    for (idx, &r) in radii.iter().enumerate() {
        let r = r.max(1.0);
        if idx == 0 {
            placed.push(Circle { x: 0.0, y: 0.0, r });
            continue;
        }
        let mut best: Option<Circle> = None;
        let mut angle = (idx as f32) * 2.399_963; // golden angle, spreads the start directions
        let mut dist = placed[0].r;
        for _ in 0..20_000 {
            let c = Circle { x: dist * angle.cos(), y: dist * angle.sin(), r };
            if !placed.iter().any(|p| overlaps(&c, p, gap)) {
                best = Some(c);
                break;
            }
            angle += 0.18;
            dist += 0.35;
        }
        placed.push(best.unwrap_or(Circle { x: dist, y: 0.0, r }));
    }
    placed
}

/// Moves the packed circles into `bounds` and scales them to fill it. Returns the circles and
/// the scale used.
pub fn fit_circles(circles: &[Circle], bounds: Rect, pad: f32) -> (Vec<Circle>, f32) {
    if circles.is_empty() {
        return (Vec::new(), 1.0);
    }
    let min_x = circles.iter().map(|c| c.x - c.r).fold(f32::INFINITY, f32::min);
    let max_x = circles.iter().map(|c| c.x + c.r).fold(f32::NEG_INFINITY, f32::max);
    let min_y = circles.iter().map(|c| c.y - c.r).fold(f32::INFINITY, f32::min);
    let max_y = circles.iter().map(|c| c.y + c.r).fold(f32::NEG_INFINITY, f32::max);
    let (w, h) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
    let s = ((bounds.w - 2.0 * pad) / w).min((bounds.h - 2.0 * pad) / h).clamp(0.05, 4.0);
    let cx = bounds.x + bounds.w / 2.0;
    let cy = bounds.y + bounds.h / 2.0;
    let (mx, my) = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
    (circles.iter().map(|c| Circle { x: cx + (c.x - mx) * s, y: cy + (c.y - my) * s, r: c.r * s }).collect(), s)
}

/// Frame-rate independent easing towards `target`: `half_life` seconds to cover half the gap.
pub fn ease(current: f32, target: f32, dt: f32, half_life: f32) -> f32 {
    if half_life <= 0.0 {
        return target;
    }
    let k = 1.0 - 0.5f32.powf(dt.clamp(0.0, 0.25) / half_life);
    let next = current + (target - current) * k;
    if (next - target).abs() < 0.002 * target.abs().max(1.0) {
        target
    } else {
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn treemap_areas_match_values_and_stay_inside() {
        let vals = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let b = Rect::new(10.0, 20.0, 600.0, 400.0);
        let rects = treemap(&vals, b);
        let total: f64 = vals.iter().sum();
        for (v, r) in vals.iter().zip(&rects) {
            let want = (v / total) as f32 * b.area();
            assert!((r.area() - want).abs() < want * 0.01 + 1.0, "{v}: {} vs {want}", r.area());
            assert!(r.x >= b.x - 0.01 && r.y >= b.y - 0.01 && r.x + r.w <= b.x + b.w + 0.5 && r.y + r.h <= b.y + b.h + 0.5);
        }
        // Tiles do not overlap.
        for (i, a) in rects.iter().enumerate() {
            for c in &rects[i + 1..] {
                let sep = a.x + a.w <= c.x + 0.01 || c.x + c.w <= a.x + 0.01 || a.y + a.h <= c.y + 0.01 || c.y + c.h <= a.y + 0.01;
                assert!(sep, "{a:?} overlaps {c:?}");
            }
        }
    }

    #[test]
    fn treemap_handles_empty_and_zero() {
        assert!(treemap(&[], Rect::new(0.0, 0.0, 10.0, 10.0)).is_empty());
        assert!(treemap(&[0.0, 0.0], Rect::new(0.0, 0.0, 10.0, 10.0)).iter().all(|r| r.area() == 0.0));
    }

    #[test]
    fn packed_circles_do_not_overlap() {
        let radii: Vec<f32> = (0..40).map(|i| 60.0 / (1.0 + i as f32 * 0.2)).collect();
        let cs = pack_circles(&radii, 2.0);
        assert_eq!(cs.len(), 40);
        for (i, a) in cs.iter().enumerate() {
            for b in &cs[i + 1..] {
                let d = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
                assert!(d >= a.r + b.r + 1.5, "overlap {a:?} {b:?}");
            }
        }
        let (fit, _) = fit_circles(&cs, Rect::new(0.0, 0.0, 800.0, 500.0), 10.0);
        assert!(fit.iter().all(|c| c.x - c.r >= 9.0 && c.y - c.r >= 9.0 && c.x + c.r <= 791.0 && c.y + c.r <= 491.0));
    }

    #[test]
    fn easing_converges() {
        let mut v = 0.0;
        for _ in 0..200 {
            v = ease(v, 100.0, 1.0 / 60.0, 0.15);
        }
        assert_eq!(v, 100.0);
        assert!(ease(0.0, 100.0, 0.15, 0.15) > 45.0);
    }
}
