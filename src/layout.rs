//! Window and sidebar layout breakpoints. Pure numbers so unit tests can cover them without egui.

#![forbid(unsafe_code)]

/// Minimum inner window size (logical pixels). Backstop so prose pages keep a usable column.
pub const MIN_WINDOW_WIDTH: f32 = 720.0;
pub const MIN_WINDOW_HEIGHT: f32 = 520.0;

/// Full sidebar width (outer panel size, including the 0.38 stroke accounting used elsewhere).
pub const SIDEBAR_FULL_WIDTH: f32 = 234.0;
/// Icon-rail width when the window is too narrow for labels.
pub const SIDEBAR_RAIL_WIDTH: f32 = 56.0;

/// Collapse the sidebar to an icon rail when the window's inner width is below this.
/// At or above this width the full labelled sidebar is shown.
pub const SIDEBAR_RAIL_BELOW: f32 = 900.0;

/// True when the sidebar should show icons only (tooltips carry the labels).
pub fn sidebar_use_rail(window_inner_width: f32) -> bool {
    window_inner_width.is_finite() && window_inner_width < SIDEBAR_RAIL_BELOW
}

/// Panel width for the current mode.
pub fn sidebar_width(window_inner_width: f32) -> f32 {
    if sidebar_use_rail(window_inner_width) {
        SIDEBAR_RAIL_WIDTH
    } else {
        SIDEBAR_FULL_WIDTH
    }
}

/// Clamp a remembered or requested inner size up to the window minimum.
pub fn clamp_inner_size(w: f32, h: f32) -> (f32, f32) {
    (w.max(MIN_WINDOW_WIDTH), h.max(MIN_WINDOW_HEIGHT))
}

/// Content column margins: tighter when the window is in the rail / narrow band.
pub fn content_margin(window_inner_width: f32) -> (f32, f32) {
    if sidebar_use_rail(window_inner_width) {
        (12.0, 16.0)
    } else {
        (28.0, 24.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_engages_below_the_breakpoint_and_full_sidebar_above() {
        assert!(sidebar_use_rail(SIDEBAR_RAIL_BELOW - 1.0));
        assert!(sidebar_use_rail(400.0));
        assert!(sidebar_use_rail(720.0));
        assert!(!sidebar_use_rail(SIDEBAR_RAIL_BELOW));
        assert!(!sidebar_use_rail(1280.0));
        assert!(!sidebar_use_rail(f32::NAN));
    }

    #[test]
    fn sidebar_width_matches_the_mode() {
        assert_eq!(sidebar_width(400.0), SIDEBAR_RAIL_WIDTH);
        assert_eq!(sidebar_width(899.0), SIDEBAR_RAIL_WIDTH);
        assert_eq!(sidebar_width(900.0), SIDEBAR_FULL_WIDTH);
        assert_eq!(sidebar_width(1400.0), SIDEBAR_FULL_WIDTH);
    }

    #[test]
    fn clamp_inner_size_never_goes_below_the_minimum() {
        assert_eq!(clamp_inner_size(400.0, 300.0), (MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT));
        assert_eq!(clamp_inner_size(1280.0, 820.0), (1280.0, 820.0));
        let (w, h) = clamp_inner_size(MIN_WINDOW_WIDTH - 0.5, MIN_WINDOW_HEIGHT + 10.0);
        assert_eq!((w, h), (MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT + 10.0));
    }

    #[test]
    fn at_the_minimum_window_the_content_column_stays_usable() {
        // 720 − rail − a little for the right edge / stroke.
        let content = MIN_WINDOW_WIDTH - SIDEBAR_RAIL_WIDTH - 8.0;
        assert!(content >= 640.0, "content column at min width should stay readable, got {content}");
        let (mx, my) = content_margin(MIN_WINDOW_WIDTH);
        assert!(mx <= 16.0 && my <= 20.0);
        let (wx, wy) = content_margin(1200.0);
        assert!(wx >= 24.0 && wy >= 20.0);
    }
}
