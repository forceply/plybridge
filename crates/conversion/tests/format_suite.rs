use plybridge_conversion::*;
use std::fs;

const SOURCE: &str = concat!(
    "[Event \"Synthetic format suite\"]\n[Site \"Test\"]\n[Date \"2024.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[WhiteElo \"2100\"]\n[BlackElo \"2000\"]\n[Result \"1-0\"]\n\n1. e4 e5 1-0\n\n",
    "[Event \"Synthetic format suite\"]\n[Site \"Test\"]\n[Date \"1999.01.01\"]\n[Round \"2\"]\n[White \"Bob\"]\n[Black \"Alice\"]\n[Result \"0-1\"]\n\n1. d4 (1. e4 e5) d5 0-1\n\n",
    "[Event \"Synthetic format suite\"]\n[Site \"Test\"]\n[Date \"2026.01.01\"]\n[Round \"3\"]\n[White \"Alice\"]\n[Black \"Carol\"]\n[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/8/R3K3 w - - 0 42\"]\n[Result \"1/2-1/2\"]\n\n42. Ra2 1/2-1/2\n\n",
    "[Event \"Synthetic format suite\"]\n[Site \"Test\"]\n[Date \"2021.01.01\"]\n[Round \"4\"]\n[White \"Dan\"]\n[Black \"Eve\"]\n[WhiteElo \"1800\"]\n[Result \"*\"]\n\n1. e4 *\n"
);
fn config(td: &tempfile::TempDir) -> FormatSuiteConfig {
    FormatSuiteConfig {
        record_limit: 10,
        runs: 2,
        scratch_parent: td.path().into(),
        scratch_budget_bytes: 128 << 20,
        query: QueryBenchmarkConfig {
            player: Some("ALICE".into()),
            page_size: 1,
            ..Default::default()
        },
        ..Default::default()
    }
}
#[test]
fn actual_strict_same_corpus_three_format_matrix() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("source.pgn");
    fs::write(&p, SOURCE).unwrap();
    let report = benchmark_formats(&p, config(&td), &Cancel::default(), |_| {}).unwrap();
    assert_eq!(report.requested_records, 10);
    assert_eq!(report.selected_records, 4);
    assert!(report.source_exhausted);
    assert!(report.source_unchanged);
    assert!(report.scratch_cleaned);
    assert!(report.scratch_cleanup_warning.is_none());
    assert_eq!(report.lanes.len(), 3);
    for lane in &report.lanes {
        assert_eq!(lane.status, BenchmarkStatus::Valid, "{lane:?}");
        assert_eq!(
            lane.logical_sha256.as_deref(),
            Some(report.canonical_sha256.as_str())
        );
        assert!(lane.storage_bytes.unwrap() > 0);
        assert_eq!(lane.read_status, BenchmarkStatus::Valid, "{lane:?}");
        assert_eq!(lane.read_trials_seconds.len(), 2);
        assert!(lane.read_median_seconds.is_some());
        let q = lane.query_report.as_ref().unwrap();
        for (c, expected) in q.cases.iter().zip([3, 3, 2, 1, 1, 2]) {
            assert_eq!(c.observed_count, Some(expected), "{c:?}");
            assert!(c.full_membership_verified);
        }
        assert_eq!(lane.query_cases.len(), 6);
        for c in lane.query_cases.iter().take(5) {
            assert!(
                matches!(c.status, BenchmarkStatus::Valid | BenchmarkStatus::Scoped),
                "{c:?}"
            );
            assert!(c.membership_sha256.is_some());
            assert!(c.median_count_or_statistics_seconds.is_some());
        }
        // PGN maps star to Unfinished, strict interchange to Missing.
        // Same membership but explorer score aggregate cannot be ranked.
        let explorer = &lane.query_cases[5];
        assert_eq!(explorer.status, BenchmarkStatus::Scoped, "{explorer:?}");
        assert!(explorer.explorer_sha256.is_some());
        assert!(explorer.median_count_or_statistics_seconds.is_none());
        assert!(explorer.median_first_page_seconds.is_none());
    }
    assert!(report.lanes[0].build_seconds.is_none());
    assert!(report.lanes[1].build_seconds.is_some());
    assert!(report.lanes[2].build_seconds.is_some());
    // Full logical sequence digest equality, not source-local numeric IDs.
    for i in 0..6 {
        assert_eq!(
            report.lanes[0].query_cases[i].membership_sha256,
            report.lanes[1].query_cases[i].membership_sha256
        );
        assert_eq!(
            report.lanes[1].query_cases[i].membership_sha256,
            report.lanes[2].query_cases[i].membership_sha256
        );
    }
    assert_eq!(fs::read_to_string(&p).unwrap(), SOURCE);
    assert_eq!(
        fs::read_dir(td.path()).unwrap().count(),
        1,
        "owned scratch cleaned, original untouched"
    );
    let receipt = td.path().join("receipt.json");
    export_format_suite_receipt(&receipt, &report).unwrap();
    let before = fs::read(&receipt).unwrap();
    let mut expected = serde_json::to_vec_pretty(&report).unwrap();
    expected.push(b'\n');
    assert_eq!(before, expected);
    let reopened: FormatSuiteReport = serde_json::from_slice(&before).unwrap();
    assert_eq!(reopened.canonical_sha256, report.canonical_sha256);
    assert!(export_format_suite_receipt(&receipt, &report).is_err());
    assert_eq!(fs::read(&receipt).unwrap(), before);
}
#[test]
fn selected_prefix_rich_brett_explicitly_unavailable_and_cleanup() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("source.pgn");
    let rich = SOURCE.replace("1. e4 e5 1-0", "1. e4 $1 {Annotated} e5 1-0");
    fs::write(&p, &rich).unwrap();
    let cfg = FormatSuiteConfig {
        record_limit: 2,
        runs: 1,
        formats: vec![Format::Pgn, Format::PlyByte, Format::ChessBase2],
        // A deliberately irrelevant executable: rich source must refuse the
        // Brett lanes before calling any helper, rather than strip annotations.
        brett_helper: Some(std::env::current_exe().unwrap()),
        ..config(&td)
    };
    let r = benchmark_formats(&p, cfg, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(r.selected_records, 2);
    assert!(!r.source_exhausted);
    for lane in r.lanes.iter().skip(2) {
        assert_eq!(lane.status, BenchmarkStatus::Unavailable);
        assert!(lane.reason.as_deref().unwrap().contains("comments or NAGs"));
        assert!(lane.storage_bytes.is_none());
        assert!(lane.read_trials_seconds.is_empty());
        assert!(
            lane.query_cases
                .iter()
                .all(|c| c.median_count_or_statistics_seconds.is_none())
        );
    }
    assert_eq!(fs::read_to_string(&p).unwrap(), rich);
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
}
#[test]
fn budget_cancel_and_bad_config_fail_without_artifacts() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("source.pgn");
    fs::write(&p, SOURCE).unwrap();
    let mut cfg = config(&td);
    cfg.scratch_budget_bytes = 16;
    assert!(benchmark_formats(&p, cfg, &Cancel::default(), |_| {}).is_err());
    let c = Cancel::default();
    c.cancel();
    assert!(
        benchmark_formats(&p, config(&td), &c, |_| {})
            .unwrap_err()
            .cancelled
    );
    let mid = Cancel::default();
    let e = benchmark_formats(&p, config(&td), &mid, |event| {
        if event.records > 0 {
            mid.cancel();
        }
    })
    .unwrap_err();
    assert!(e.cancelled, "{e:?}");
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
    let mut cfg = config(&td);
    cfg.formats = vec![Format::Pgn, Format::Pgn];
    assert!(benchmark_formats(&p, cfg, &Cancel::default(), |_| {}).is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), SOURCE);
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
}

#[test]
fn optional_actual_brett_same_corpus_read_scope() {
    let Some(helper) = std::env::var_os("PLYBRIDGE_TEST_BRETT") else {
        return;
    };
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("source.pgn");
    let rich = r#"[Event "Synthetic official writer"]
[Site "Test venue"]
[Date "2026.01.01"]
[Round "1"]
[White "Alice"]
[Black "Bob"]
[Result "1-0"]

{Opening note} 1. e4 $1 {Central control} (1. d4 d5 {Alternative position} 2. c4) e5 2. Nf3 Nc6 1-0
"#;
    fs::write(&p, rich).unwrap();
    let cfg = FormatSuiteConfig {
        runs: 1,
        formats: vec![Format::Pgn, Format::ChessBase, Format::ChessBase2],
        brett_helper: Some(helper.into()),
        ..config(&td)
    };
    let r = benchmark_formats(&p, cfg, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(
        r.lanes[1].status,
        BenchmarkStatus::Valid,
        "{:#?}",
        r.lanes[1]
    );
    assert_eq!(
        r.lanes[1].read_status,
        BenchmarkStatus::Valid,
        "{:#?}",
        r.lanes[1]
    );
    assert_eq!(
        r.lanes[1].logical_sha256.as_deref(),
        Some(r.canonical_sha256.as_str())
    );
    assert!(r.lanes[1].builder_executable_sha256.is_some());
    assert_eq!(r.lanes[2].status, BenchmarkStatus::Unavailable);
    assert!(r.scratch_cleaned);
    assert_eq!(fs::read_to_string(&p).unwrap(), rich);
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);

    // The same admitted writer on a source without comments or NAGs must
    // support both classic and generation 0x26 2CBH, not merely return N/A.
    let portable = r#"[Event "Synthetic tournament"]
[Site "Test venue"]
[Date "2026.01.01"]
[Round "1"]
[White "Alice"]
[Black "Bob"]
[Result "1-0"]

1. e4 e5 (1... c5 2. Nf3) 2. Nf3 Nc6 1-0
"#;
    fs::write(&p, portable).unwrap();
    let cfg = FormatSuiteConfig {
        runs: 1,
        formats: vec![
            Format::Pgn,
            Format::PlyByte,
            Format::Scid4,
            Format::ChessBase,
            Format::ChessBase2,
        ],
        brett_helper: std::env::var_os("PLYBRIDGE_TEST_BRETT").map(Into::into),
        ..config(&td)
    };
    let r = benchmark_formats(&p, cfg, &Cancel::default(), |_| {}).unwrap();
    for lane in &r.lanes {
        assert_eq!(lane.status, BenchmarkStatus::Valid, "{lane:#?}");
        assert_eq!(lane.read_status, BenchmarkStatus::Valid, "{lane:#?}");
        assert_eq!(
            lane.logical_sha256.as_deref(),
            Some(r.canonical_sha256.as_str())
        );
    }
    assert!(r.scratch_cleaned);
    assert_eq!(fs::read_to_string(&p).unwrap(), portable);
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
}
