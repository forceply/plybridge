//! Presentation-only wording shared by the native workspace and its tests.
pub(crate) fn records(count: u64) -> String {
    format!("{count} {}", if count == 1 { "record" } else { "records" })
}

pub(crate) fn loss_summary(cancelled: bool, fields: u64, excluded: u64) -> Option<String> {
    if cancelled && fields == 0 && excluded == 0 {
        return None;
    }
    let prefix = if cancelled {
        "Observed before cancellation: "
    } else {
        ""
    };
    Some(format!(
        "{prefix}{fields} lost {} · {excluded} excluded {}",
        if fields == 1 { "field" } else { "fields" },
        if excluded == 1 { "record" } else { "records" }
    ))
}

pub(crate) fn cancelled_status(verified: bool) -> &'static str {
    if verified {
        "Staged output verified; publication not completed."
    } else {
        "Verification not completed."
    }
}

/// A successful report may still contain scoped, failed, or unavailable
/// workloads. Only a Valid case with exact membership counts as verified;
/// show every other category rather than presenting a misleading all-green
/// summary. The visible text is also the exact accessible live status.
pub(crate) fn query_completion(
    observations: impl IntoIterator<Item = (plybridge_conversion::BenchmarkStatus, bool)>,
) -> String {
    use plybridge_conversion::BenchmarkStatus;
    let (mut verified, mut scoped, mut invalid, mut unavailable) = (0, 0, 0, 0);
    for (status, full_membership_verified) in observations {
        match status {
            BenchmarkStatus::Valid if full_membership_verified => verified += 1,
            BenchmarkStatus::Scoped => scoped += 1,
            BenchmarkStatus::Unavailable => unavailable += 1,
            BenchmarkStatus::Valid | BenchmarkStatus::Invalid => invalid += 1,
        }
    }
    let total = verified + scoped + invalid + unavailable;
    let mut summary = format!("{verified}/{total} query workloads verified");
    for (count, reason) in [
        (scoped, "scoped"),
        (invalid, "invalid"),
        (unavailable, "unavailable"),
    ] {
        if count > 0 {
            summary.push_str(&format!(" · {count} {reason}"));
        }
    }
    summary
}

pub(crate) fn relative_read_time(time: f64, best: f64, wide: bool) -> String {
    // "Time vs fastest" describes elapsed-duration ratio, not speedup.
    let ratio = if (time - best).abs() <= f64::EPSILON {
        "Fastest".into()
    } else {
        format!("{:.2}×", time / best)
    };
    if wide {
        ratio
    } else {
        format!("Time vs fastest: {ratio}")
    }
}

/// Reserve a separate primary action strip only when the scaled viewport
/// leaves ample room to read and navigate settings. Tiny windows retain
/// the exact same inline action in the scrollable document.
pub(crate) fn pin_comparison_action(width: f32, height: f32, scale: f32) -> bool {
    scale.is_finite()
        && scale > 0.
        && width.is_finite()
        && height.is_finite()
        && width / scale >= 320.
        && height / scale >= 380.
}

/// App-owned semantic badge palette, independent of the toolkit's text
/// inheritance. Labels set their own foreground, so both the tag and its
/// label must explicitly use the same admitted palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BadgeTone {
    Success,
    Warning,
    Danger,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BadgePalette {
    pub background: u32,
    pub foreground: u32,
    pub border: u32,
}

pub(crate) fn badge_palette(tone: BadgeTone, dark: bool) -> Option<BadgePalette> {
    use BadgeTone::*;
    let (background, foreground, border) = match (tone, dark) {
        (Success, false) => (0xe7f7ed, 0x14532d, 0x15803d),
        (Warning, false) => (0xfff4ce, 0x684700, 0x946200),
        (Danger, false) => (0xfeecec, 0x861d24, 0xb8323c),
        (Success, true) => (0x123d2b, 0xa7f3d0, 0x34d399),
        (Warning, true) => (0x392a0c, 0xfce7a0, 0xe3b341),
        (Danger, true) => (0x412024, 0xffd1d1, 0xf87882),
        (Neutral, _) => return None,
    };
    Some(BadgePalette {
        background,
        foreground,
        border,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = ((color >> shift) & 0xff) as f64 / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn semantic_badges_have_aaa_text_and_visible_borders_in_both_themes() {
        use BadgeTone::*;
        for dark in [false, true] {
            let surfaces = if dark {
                [0x0a0a0a, 0x262626]
            } else {
                [0xffffff, 0xf5f5f5]
            };
            for tone in [Success, Warning, Danger] {
                let p = badge_palette(tone, dark).unwrap();
                assert!(contrast(p.foreground, p.background) >= 7.0);
                assert!(contrast(p.border, p.background) >= 3.0);
                for surface in surfaces {
                    assert!(contrast(p.foreground, surface) >= 7.0);
                    assert!(contrast(p.border, surface) >= 3.0);
                }
            }
        }
        // The actual pre-fix Mac dark screenshot sampled #FBFBFB over #00DE9B.
        assert!(contrast(0xfbfbfb, 0x00de9b) < 2.0);
        assert!(badge_palette(Neutral, false).is_none());
        assert!(badge_palette(Neutral, true).is_none());
    }
    #[test]
    fn persistent_action_leaves_room_at_enlarged_and_tiny_viewports() {
        assert!(pin_comparison_action(760., 820., 1.));
        assert!(pin_comparison_action(1160., 820., 2.));
        assert!(pin_comparison_action(760., 820., 2.));
        assert!(!pin_comparison_action(760., 560., 2.));
        assert!(!pin_comparison_action(600., 820., 2.));
        assert!(!pin_comparison_action(760., 820., 0.));
        assert!(!pin_comparison_action(f32::NAN, 820., 1.));
    }
    #[test]
    fn singular_and_plural_counts() {
        assert_eq!(records(0), "0 records");
        assert_eq!(records(1), "1 record");
        assert_eq!(records(2), "2 records");
    }
    #[test]
    fn cancellation_never_claims_zero_completed_loss() {
        assert_eq!(loss_summary(true, 0, 0), None);
        assert_eq!(
            loss_summary(true, 1, 2).as_deref(),
            Some("Observed before cancellation: 1 lost field · 2 excluded records")
        );
        assert_eq!(
            loss_summary(false, 0, 0).as_deref(),
            Some("0 lost fields · 0 excluded records")
        );
        assert_eq!(cancelled_status(false), "Verification not completed.");
        assert_eq!(
            cancelled_status(true),
            "Staged output verified; publication not completed."
        );
    }
    #[test]
    fn query_summary_does_not_count_scoped_or_unverified_membership_as_verified() {
        use plybridge_conversion::BenchmarkStatus::*;
        assert_eq!(
            query_completion([(Valid, true); 6]),
            "6/6 query workloads verified"
        );
        assert_eq!(
            query_completion([
                (Valid, true),
                (Scoped, true),
                (Invalid, true),
                (Unavailable, false),
                (Valid, false)
            ]),
            "1/5 query workloads verified · 1 scoped · 2 invalid · 1 unavailable"
        );
    }

    #[test]
    fn relative_time_expresses_duration_not_speed() {
        assert_eq!(
            relative_read_time(1.57, 1., false),
            "Time vs fastest: 1.57×"
        );
        assert_eq!(relative_read_time(1.57, 1., true), "1.57×");
        assert_eq!(relative_read_time(1., 1., true), "Fastest");
    }
}
