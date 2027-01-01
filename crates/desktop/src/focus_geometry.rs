//! Pure, one-axis minimal reveal math; all positions are viewport-relative
//! logical pixels from actual element layout, never estimated section heights.
pub(crate) fn reveal_offset(
    current: f32,
    maximum: f32,
    viewport: (f32, f32),
    target: (f32, f32),
    margin: f32,
) -> f32 {
    let (top, bottom) = viewport;
    let (target_top, target_bottom) = target;
    if ![
        current,
        maximum,
        top,
        bottom,
        target_top,
        target_bottom,
        margin,
    ]
    .iter()
    .all(|v| v.is_finite())
        || maximum < 0.
        || bottom <= top
        || target_bottom <= target_top
    {
        return current;
    }
    let margin = margin.max(0.).min((bottom - top) / 4.);
    let inner_top = top + margin;
    let inner_bottom = bottom - margin;
    let delta = if target_bottom - target_top > inner_bottom - inner_top {
        // A control taller than the viewport cannot fit. Prefer its leading
        // edge (e.g. a table header) rather than oscillate between edges.
        inner_top - target_top
    } else if target_top < inner_top {
        inner_top - target_top
    } else if target_bottom > inner_bottom {
        inner_bottom - target_bottom
    } else {
        0.
    };
    (current + delta).clamp(-maximum, 0.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_controls_do_not_jump() {
        assert_eq!(reveal_offset(-90., 500., (0., 400.), (20., 108.), 4.), -90.);
        assert_eq!(reveal_offset(-90., 500., (0., 400.), (4., 396.), 4.), -90.);
    }
    #[test]
    fn clipped_buttons_scroll_the_minimum_in_each_direction() {
        assert_eq!(reveal_offset(0., 1200., (0., 820.), (775., 863.), 4.), -47.);
        assert_eq!(
            reveal_offset(-950., 1200., (0., 820.), (-24., 64.), 4.),
            -922.
        );
        assert_eq!(
            reveal_offset(-50., 1200., (40., 440.), (410., 498.), 4.),
            -112.
        );
    }
    #[test]
    fn oversized_controls_and_scroll_edges_have_deterministic_behavior() {
        assert_eq!(
            reveal_offset(-50., 800., (0., 400.), (100., 600.), 4.),
            -146.
        );
        assert_eq!(
            reveal_offset(-780., 800., (0., 400.), (385., 473.), 4.),
            -800.
        );
        assert_eq!(reveal_offset(-5., 800., (0., 400.), (-20., 68.), 4.), 0.);
    }
    #[test]
    fn retained_focus_after_text_reflow_reveals_clipped_header() {
        // Real hosted 175% focused button from 9da7506; the old 200%
        // layout left its top 11px above the client viewport.
        assert_eq!(
            reveal_offset(-100., 900., (0., 820.), (-11., 66.), 4.),
            -85.
        );
    }
    #[test]
    fn malformed_geometry_never_scrolls() {
        assert_eq!(reveal_offset(-30., 800., (10., 10.), (5., 9.), 4.), -30.);
        assert_eq!(
            reveal_offset(-30., 800., (0., 400.), (f32::NAN, 9.), 4.),
            -30.
        );
    }
}
