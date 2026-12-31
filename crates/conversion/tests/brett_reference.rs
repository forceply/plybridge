use plybridge_conversion::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native")
        .join(rel)
}
const PORTABLE: &str = "[Event \"Synthetic tournament\"]\n[Site \"Test venue\"]\n[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"1-0\"]\n\n1. e4 e5 (1... c5 2. Nf3) 2. Nf3 Nc6 1-0\n";
#[test]
fn actual_brett_independent_export_and_scope() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_BRETT") else {
        return;
    };
    let exe = Path::new(&exe);
    let cancel = Cancel::default();
    let td = tempfile::tempdir().unwrap();
    let pgn = td.path().join("portable.pgn");
    fs::write(&pgn, PORTABLE).unwrap();
    let modern = td.path().join("native26.2cbh");
    assert!(
        Command::new(exe)
            .arg("write")
            .arg(&pgn)
            .arg(&modern)
            .status()
            .unwrap()
            .success()
    );
    let si4 = td.path().join("native.scid4");
    let r = execute(
        plan(&pgn, Format::Pgn, &si4, Format::Scid4, Policy::Strict).unwrap(),
        &cancel,
        |_| {},
    );
    assert_eq!(r.outcome, Outcome::Completed);
    for (path, format) in [
        (fixture("classic/synthetic-classic.cbh"), Format::ChessBase),
        (modern, Format::ChessBase2),
        (si4.join("database.si4"), Format::Scid4),
        (pgn, Format::Pgn),
    ] {
        let r = benchmark_export(
            &path,
            format,
            ReferenceBackend::Brett,
            exe,
            1,
            &cancel,
            |_| {},
        )
        .unwrap();
        eprintln!("Brett actual {format:?}: {:?}", r.lanes);
        assert_eq!(r.reference_records, 1);
        assert!(
            r.lanes.iter().all(|l| matches!(
                l.status,
                BenchmarkStatus::Valid | BenchmarkStatus::Scoped
            ) && l.trials.len() == 1
                && l.trials[0].digest == r.reference_digest),
            "{r:?}"
        );
    }
    let r = benchmark_export(
        &fixture("modern/synthetic-modern.2cbh"),
        Format::ChessBase2,
        ReferenceBackend::Brett,
        exe,
        1,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(r.lanes[1].status, BenchmarkStatus::Unavailable);
    assert!(r.lanes[1].reason.as_deref().unwrap().contains("0x00"));
    assert!(r.lanes[1].median_seconds.is_none() && r.lanes[1].trials.is_empty());
}
