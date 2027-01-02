use plybridge_conversion::*;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const SOURCE: &str = concat!(
    "[Event \"Synthetic query suite\"]\n[Site \"Test\"]\n[Date \"2024.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[WhiteElo \"2100\"]\n[BlackElo \"2000\"]\n[Result \"1-0\"]\n\n1. e4 e5 1-0\n\n",
    "[Event \"Synthetic query suite\"]\n[Site \"Test\"]\n[Date \"1999.01.01\"]\n[Round \"2\"]\n[White \"Bob\"]\n[Black \"Alice\"]\n[Result \"0-1\"]\n\n1. d4 (1. e4 e5) d5 0-1\n\n",
    "[Event \"Synthetic query suite\"]\n[Site \"Test\"]\n[Date \"2026.01.01\"]\n[Round \"3\"]\n[White \"Alice\"]\n[Black \"Carol\"]\n[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/8/R3K3 w - - 0 42\"]\n[Result \"1/2-1/2\"]\n\n42. Ra2 1/2-1/2\n\n",
    "[Event \"Synthetic query suite\"]\n[Site \"Test\"]\n[Date \"2021.01.01\"]\n[Round \"4\"]\n[White \"Dan\"]\n[Black \"Eve\"]\n[WhiteElo \"1800\"]\n[Result \"*\"]\n\n1. e4 *\n"
);
fn check_report(r: &QueryBenchmarkReport) {
    assert_eq!(r.source_coverage.games, 4);
    assert_eq!(r.cases.len(), 6);
    for (case, expected) in r.cases.iter().zip([3, 3, 2, 1, 1, 2]) {
        assert_eq!(case.expected_count, Some(expected), "{case:?}");
        assert!(
            matches!(
                case.status,
                BenchmarkStatus::Valid | BenchmarkStatus::Scoped
            ),
            "{:?}: {case:?}",
            r.driver.format
        );
        assert!(case.full_membership_verified, "{case:?}");
        assert_eq!(
            case.expected_membership_sha256,
            case.observed_membership_sha256
        );
        assert_eq!(case.observed_count, Some(expected));
        assert_eq!(case.first_page_rows, 1);
        assert_eq!(case.trials.len(), 1);
        assert!(case.median_count_or_statistics_seconds.is_some());
        assert!(case.median_first_page_seconds.is_some());
    }
    assert_eq!(r.cases[5].explorer_buckets, Some(2));
    assert_eq!(
        r.cases[5].expected_explorer_sha256,
        r.cases[5].observed_explorer_sha256
    );
    assert!(r.cases[5].expected_explorer_sha256.is_some());
    assert!(r.preparation_seconds.is_some());
}
#[test]
fn actual_query_suite_pgn_and_native_formats() {
    let td = tempfile::tempdir().unwrap();
    let pgn = td.path().join("source.pgn");
    fs::write(&pgn, SOURCE).unwrap();
    let cancel = Cancel::default();
    let config = QueryBenchmarkConfig {
        player: Some("ALICE".into()),
        runs: 1,
        page_size: 1,
        ..Default::default()
    };
    let report = benchmark_queries(&pgn, Format::Pgn, config.clone(), &cancel, |_| {}).unwrap();
    check_report(&report);
    assert_eq!(report.cases[5].pgn_native_star_result_count, 1);
    assert_eq!(report.cases[5].status, BenchmarkStatus::Scoped);
    // Export the same typed query report, including scoped and unranked evidence.
    let receipt = td.path().join("query-benchmark.json");
    export_query_benchmark_receipt(&receipt, &report).unwrap();
    let bytes = fs::read(&receipt).unwrap();
    let mut expected = serde_json::to_vec_pretty(&report).unwrap();
    expected.push(b'\n');
    assert_eq!(bytes, expected);
    // Exact bytes above are the report contract, including every timing.
    // Parsing decimal f64 values can round by one ULP in serde_json's
    // default parser; do not compare that conversion with to_value().
    // Independently reopen the typed report and repeat the semantic oracle.
    let reopened: QueryBenchmarkReport = serde_json::from_slice(&bytes).unwrap();
    check_report(&reopened);
    assert_eq!(reopened.cases[5].pgn_native_star_result_count, 1);
    assert_eq!(reopened.cases[5].status, BenchmarkStatus::Scoped);
    assert!(export_query_benchmark_receipt(&receipt, &report).is_err());
    assert_eq!(fs::read(&receipt).unwrap(), bytes);
    assert!(export_query_benchmark_receipt(&pgn, &report).is_err());
    assert_eq!(fs::read_to_string(&pgn).unwrap(), SOURCE);
    fs::remove_file(&receipt).unwrap();
    // Independently authored exact membership expectations for the indexed
    // PGN's source-local ordinal, not only equal count. Variation-only e4
    // does not qualify the mainline query.
    for (case, ids) in report.cases.iter().zip([
        &[0u64, 1, 2][..],
        &[0u64, 2, 3],
        &[0u64, 3],
        &[2u64],
        &[0u64],
    ]) {
        let mut sha = Sha256::new();
        for id in ids {
            sha.update(id.to_le_bytes());
        }
        assert_eq!(
            case.observed_membership_sha256.as_deref(),
            Some(format!("{:x}", sha.finalize()).as_str())
        );
    }

    assert!(report.disposable_index_bytes.unwrap() > 0);
    assert_eq!(
        fs::read_dir(td.path()).unwrap().count(),
        1,
        "PGN benchmark must not leave a sidecar"
    );
    let pbyte = td.path().join("converted.pbyte");
    let receipt = execute(
        plan(&pgn, Format::Pgn, &pbyte, Format::PlyByte, Policy::Strict).unwrap(),
        &cancel,
        |_| {},
    );
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    let original = fs::read(&pbyte).unwrap();
    let native =
        benchmark_queries(&pbyte, Format::PlyByte, config.clone(), &cancel, |_| {}).unwrap();
    check_report(&native);
    assert_ne!(
        report.cases[5].observed_explorer_sha256,
        native.cases[5].observed_explorer_sha256
    );
    for (a, b) in report.cases.iter().zip(&native.cases) {
        assert_eq!(
            a.verified_sequence_membership_sha256,
            b.verified_sequence_membership_sha256
        );
        assert!(a.verified_sequence_membership_sha256.is_some());
    }
    assert_eq!(fs::read(&pbyte).unwrap(), original);
    let scid = td.path().join("scid.scid4");
    let receipt = execute(
        plan(&pgn, Format::Pgn, &scid, Format::Scid4, Policy::Strict).unwrap(),
        &cancel,
        |_| {},
    );
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    let header = scid.join("database.si4");
    let original = fs::read(&header).unwrap();
    let scid_report = benchmark_queries(&header, Format::Scid4, config, &cancel, |_| {}).unwrap();
    check_report(&scid_report);
    for (a, b) in report.cases.iter().zip(&scid_report.cases) {
        assert_eq!(
            a.verified_sequence_membership_sha256,
            b.verified_sequence_membership_sha256
        );
    }
    assert_eq!(fs::read(&header).unwrap(), original);
    assert_eq!(fs::read_to_string(&pgn).unwrap(), SOURCE);
}
#[test]
fn exact_membership_limit_and_cancel_never_rank_unverified_work() {
    let td = tempfile::tempdir().unwrap();
    let pgn = td.path().join("source.pgn");
    fs::write(&pgn, SOURCE).unwrap();
    let c = Cancel::default();
    let config = QueryBenchmarkConfig {
        player: Some("Alice".into()),
        runs: 1,
        membership_limit: 1,
        ..Default::default()
    };
    let report = benchmark_queries(&pgn, Format::Pgn, config.clone(), &c, |_| {}).unwrap();
    for case in report
        .cases
        .iter()
        .filter(|c| c.expected_count.unwrap_or_default() > 1)
    {
        assert_eq!(case.status, BenchmarkStatus::Unavailable);
        assert!(!case.full_membership_verified);
        assert!(case.median_first_page_seconds.is_none());
        assert!(case.trials.is_empty());
    }
    c.cancel();
    assert!(
        benchmark_queries(&pgn, Format::Pgn, config, &c, |_| {})
            .unwrap_err()
            .cancelled
    );
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
}
#[test]
fn actual_chessbase_query_adapters_report_scope() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native");
    for (relative, format, expected) in [
        ("classic/synthetic-classic.cbh", Format::ChessBase, 1),
        ("modern/synthetic-modern.2cbh", Format::ChessBase2, 0),
    ] {
        let path = fixture.join(relative);
        let before = fs::read(&path).unwrap();
        let r = benchmark_queries(
            &path,
            format,
            QueryBenchmarkConfig {
                runs: 1,
                ..Default::default()
            },
            &Cancel::default(),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            r.cases
                .iter()
                .find(|c| c.operation == "Exact position (mainline)")
                .unwrap()
                .expected_count,
            Some(expected)
        );
        for case in &r.cases {
            assert_ne!(
                case.status,
                BenchmarkStatus::Invalid,
                "{relative}: {case:?}"
            );
            if matches!(
                case.status,
                BenchmarkStatus::Valid | BenchmarkStatus::Scoped
            ) {
                assert!(case.full_membership_verified);
                assert_eq!(
                    case.expected_membership_sha256,
                    case.observed_membership_sha256
                );
            }
        }
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}
