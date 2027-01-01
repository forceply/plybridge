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

pub(crate) fn relative_read_time(time: f64, best: f64, multiline: bool) -> String {
    if (time - best).abs() <= f64::EPSILON {
        "Fastest measured read".into()
    } else {
        format!(
            "{:.2}×{}as long as fastest",
            time / best,
            if multiline { "\n" } else { " " }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn relative_time_expresses_duration_not_speed() {
        assert_eq!(
            relative_read_time(1.57, 1., false),
            "1.57× as long as fastest"
        );
        assert_eq!(
            relative_read_time(1.57, 1., true),
            "1.57×\nas long as fastest"
        );
        assert_eq!(relative_read_time(1., 1., true), "Fastest measured read");
    }
}
