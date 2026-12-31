//! Presentation of the shared core's existing debug-spelled Fact<Score> value.
//! Keep missing, unsupported and undecodable facts separate from an unfinished
//! game. This is a UI-only adapter, not a change to the CLI JSON contract.
pub(crate) fn score_text(value: &str) -> (&'static str, &'static str) {
    match value {
        "Value(WhiteWin)" | "WhiteWin" => ("1–0", "White wins, 1–0"),
        "Value(BlackWin)" | "BlackWin" => ("0–1", "Black wins, 0–1"),
        "Value(Draw)" | "Draw" => ("½–½", "Draw, ½–½"),
        "Value(BothLost)" | "BothLost" => ("0–0", "Both lost, 0–0"),
        "Value(Unfinished)" | "Unfinished" => ("*", "Unfinished"),
        "Missing" => ("Unknown", "Result missing"),
        "Undecodable" => ("Unreadable", "Result undecodable"),
        "Unsupported" => ("Unsupported", "Result unsupported"),
        _ => ("Unknown", "Unrecognized result"),
    }
}

#[cfg(test)]
mod tests {
    use super::score_text;

    #[test]
    fn chessdb_fact_scores_and_legacy_plain_scores_are_presented_precisely() {
        for (value, display, announced) in [
            ("WhiteWin", "1–0", "White wins, 1–0"),
            ("BlackWin", "0–1", "Black wins, 0–1"),
            ("Draw", "½–½", "Draw, ½–½"),
            ("BothLost", "0–0", "Both lost, 0–0"),
            ("Unfinished", "*", "Unfinished"),
        ] {
            assert_eq!(score_text(value), (display, announced));
            assert_eq!(score_text(&format!("Value({value})")), (display, announced));
        }
    }

    #[test]
    fn unknown_and_invalid_facts_never_look_like_unfinished_games() {
        assert_eq!(score_text("Missing"), ("Unknown", "Result missing"));
        assert_eq!(
            score_text("Unsupported"),
            ("Unsupported", "Result unsupported")
        );
        assert_eq!(
            score_text("Undecodable"),
            ("Unreadable", "Result undecodable")
        );
        assert_eq!(score_text(""), ("Unknown", "Unrecognized result"));
        assert_eq!(
            score_text("Value(White"),
            ("Unknown", "Unrecognized result")
        );
    }
}
