use plybridge_conversion::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn native_fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native")
        .join(rel)
}
fn convert_native(source: &Path, format: Format, dest: &Path, c: &Cancel) -> Receipt {
    execute(
        plan(
            source,
            format,
            dest,
            destination_format(dest).unwrap(),
            Policy::NativeProjection,
        )
        .unwrap(),
        c,
        |_| {},
    )
}
#[test]
fn chessbase_real_synthetic_families() {
    let dir = tempfile::tempdir().unwrap();
    let c = Cancel::default();
    for (i, path, format, slots) in [
        (0, "classic/synthetic-classic.cbh", Format::ChessBase, 2),
        (1, "modern/synthetic-modern.2cbh", Format::ChessBase2, 1),
    ] {
        let source = native_fixture(path);
        let original = fs::read(&source).unwrap();
        assert_eq!(detect(&source).unwrap(), format);
        let inspected = inspect(&source, format, 4, &c).unwrap();
        assert_eq!(inspected.preview.len(), 1);
        assert_eq!(inspected.preview[0].plies, 2);
        let output = dir.path().join(format!("{i}.pbyte"));
        let receipt = convert_native(&source, format, &output, &c);
        assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
        assert_eq!(receipt.source_coverage.slots, slots);
        assert_eq!(receipt.written_records, 1);
        assert!(receipt.verification.unwrap().equal);
        let pgn = dir.path().join(format!("{i}.pgn"));
        let receipt = convert_native(&source, format, &pgn, &c);
        assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
        assert!(receipt.verification.unwrap().equal);
        let text = fs::read_to_string(&pgn).unwrap();
        assert!(
            text.contains(if i == 0 { "e4 e5" } else { "d4 d5" }),
            "{text}"
        );
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}
fn write_si4(dir: &Path, n: u64) {
    let c = Cancel::default();
    let mut game = None;
    plybyte::pgn::read_pgn(b"[Event \"Synthetic\"]\n[Site \"Example\"]\n[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"1-0\"]\n\n1. e4 e5 1-0\n".as_slice(),&c,|g|{game=Some(g);Ok(())}).unwrap();
    let game = game.unwrap();
    let attributes = chessdb::record::records::RecordAttributes::authored(&game).unwrap();
    let record = chessdb::record::records::PlayableRecord { game, attributes };
    assert_eq!(
        scidvault::si4_export::create(dir, (0..n).map(|_| Ok(&record)), &c).unwrap(),
        n
    );
}
#[test]
fn scid_writer_and_reader_roundtrip() {
    let td = tempfile::tempdir().unwrap();
    let family = td.path().join("family");
    write_si4(&family, 3);
    let source = family.join("database.si4");
    let c = Cancel::default();
    let before = fs::read(&source).unwrap();
    let receipt = convert_native(&source, Format::Scid4, &td.path().join("out.pbyte"), &c);
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert_eq!(receipt.written_records, 3);
    assert!(receipt.verification.unwrap().equal);
    assert!(
        verify(
            &source,
            Format::Scid4,
            &td.path().join("out.pbyte"),
            Format::PlyByte,
            Policy::NativeProjection,
            &c
        )
        .unwrap()
        .equal
    );
    let pgn = td.path().join("out.pgn");
    let receipt = convert_native(&source, Format::Scid4, &pgn, &c);
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert!(receipt.verification.unwrap().equal);
    assert_eq!(fs::read_to_string(pgn).unwrap().matches("e4 e5").count(), 3);
    let bench = benchmark_read(&source, Format::Scid4, 2, &c, |_| {}).unwrap();
    assert_eq!(bench.reference_records, 3);
    assert_ne!(bench.lanes[0].status, BenchmarkStatus::Invalid, "{bench:?}");
    assert_eq!(fs::read(&source).unwrap(), before);
}
#[test]
fn scid5_synthetic_geometry() {
    let source = native_fixture("scid5/geometry.si5");
    let c = Cancel::default();
    assert_eq!(detect(&source).unwrap(), Format::Scid5);
    let bench = benchmark_read(&source, Format::Scid5, 1, &c, |_| {}).unwrap();
    assert_eq!(bench.reference_records, 112);
    assert_ne!(bench.lanes[0].status, BenchmarkStatus::Invalid, "{bench:?}");
    let td = tempfile::tempdir().unwrap();
    let receipt = convert_native(&source, Format::Scid5, &td.path().join("out.pbyte"), &c);
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert_eq!(receipt.written_records, 112);
}
#[test]
fn optional_official_scid_reference() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_SCIDPGN") else {
        return;
    };
    let target = tempfile::tempdir().unwrap();
    let family = target.path().join("family");
    write_si4(&family, 1000);
    let source = family.join("database.si4");
    let before = ["si4", "sg4", "sn4"].map(|ext| fs::read(source.with_extension(ext)).unwrap());
    let c = Cancel::default();
    let report =
        benchmark_scid_export(&source, Format::Scid4, Path::new(&exe), 3, &c, |_| {}).unwrap();
    eprintln!("{}", serde_json::to_string_pretty(&report).unwrap());
    assert_eq!(report.reference_records, 1000);
    assert!(report.permitted_projection_losses.as_ref().unwrap().fields > 0);
    for lane in &report.lanes {
        assert_eq!(lane.status, BenchmarkStatus::Scoped, "{lane:?}");
        assert_eq!(lane.trials.len(), 3);
        assert!(
            lane.trials
                .iter()
                .all(|t| t.digest == report.reference_digest
                    && t.records == 1000
                    && t.output_bytes.is_some())
        );
    }
    assert_eq!(
        before,
        ["si4", "sg4", "sn4"].map(|ext| fs::read(source.with_extension(ext)).unwrap())
    );
}
#[test]
fn bounded_archive_and_corrupt_source() {
    let source = native_fixture("synthetic.cbv");
    let c = Cancel::default();
    let original = fs::read(&source).unwrap();
    let td = tempfile::tempdir().unwrap();
    let receipt = convert_native(
        &source,
        Format::ChessBaseArchive,
        &td.path().join("archive.pbyte"),
        &c,
    );
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert_eq!(receipt.written_records, 1);
    assert_eq!(receipt.source_coverage.archive_members, 7);
    assert_eq!(fs::read(&source).unwrap(), original);
    let mut broken = original;
    broken.truncate(10);
    let invalid = td.path().join("invalid.cbv");
    fs::write(&invalid, broken).unwrap();
    assert!(inspect(&invalid, Format::ChessBaseArchive, 2, &c).is_err());
}

#[cfg(unix)]
#[test]
fn wrong_reference_output_is_not_ranked() {
    use std::os::unix::fs::PermissionsExt;
    let td = tempfile::tempdir().unwrap();
    let family = td.path().join("family");
    write_si4(&family, 3);
    let source = family.join("database.si4");
    let wrong = td.path().join("wrong-export");
    fs::write(&wrong, b"#!/bin/sh\nprintf '1. d4 d5 *\\n'\n").unwrap();
    fs::set_permissions(&wrong, fs::Permissions::from_mode(0o700)).unwrap();
    let c = Cancel::default();
    let report = benchmark_scid_export(&source, Format::Scid4, &wrong, 1, &c, |_| {}).unwrap();
    assert_eq!(report.lanes[0].status, BenchmarkStatus::Scoped);
    assert_eq!(report.lanes[1].status, BenchmarkStatus::Invalid);
    assert!(report.lanes[1].reason.is_some());
    assert!(report.lanes[1].median_seconds.is_none());
    assert!(report.lanes[1].records_per_second.is_none());
}

#[test]
fn optional_latest_pgn_extract_reference() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_PGN_EXTRACT") else {
        return;
    };
    let c = Cancel::default();
    let td = tempfile::tempdir().unwrap();
    let simple = td.path().join("simple.pgn");
    let record = "[Event \"Synthetic\"]\n[Site \"Example\"]\n[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"1-0\"]\n\n1. e4 $1 (1. d4 d5) e5 1-0\n\n";
    fs::write(&simple, record.repeat(1000)).unwrap();
    let before = fs::read(&simple).unwrap();
    let report = benchmark_export(
        &simple,
        Format::Pgn,
        ReferenceBackend::PgnExtract,
        Path::new(&exe),
        3,
        &c,
        |_| {},
    )
    .unwrap();
    eprintln!(
        "PGN portable reference: {}",
        serde_json::to_string_pretty(&report).unwrap()
    );
    assert_eq!(report.reference_records, 1000);
    assert!(report.permitted_projection_losses.as_ref().unwrap().fields == 0);
    for lane in &report.lanes {
        assert_eq!(lane.status, BenchmarkStatus::Valid, "{lane:?}");
        assert_eq!(lane.trials.len(), 3);
        assert!(
            lane.trials
                .iter()
                .all(|t| t.digest == report.reference_digest && t.records == 1000)
        );
    }
    assert_eq!(before, fs::read(&simple).unwrap());
    let rich = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/annotated.pgn");
    let report = benchmark_export(
        &rich,
        Format::Pgn,
        ReferenceBackend::PgnExtract,
        Path::new(&exe),
        1,
        &c,
        |_| {},
    )
    .unwrap();
    eprintln!(
        "PGN comment-placement reference: {}",
        serde_json::to_string_pretty(&report).unwrap()
    );
    assert_eq!(report.lanes[0].status, BenchmarkStatus::Valid);
    assert_eq!(report.lanes[1].status, BenchmarkStatus::Invalid);
    assert!(report.lanes[1].median_seconds.is_none());
}

#[test]
fn optional_current_cbtool_reference() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_CBTOOL") else {
        return;
    };
    let c = Cancel::default();
    for (rel, format) in [
        ("classic/synthetic-classic.cbh", Format::ChessBase),
        ("modern/synthetic-modern.2cbh", Format::ChessBase2),
    ] {
        let source = native_fixture(rel);
        let before = fs::read(&source).unwrap();
        let report = benchmark_export(
            &source,
            format,
            ReferenceBackend::OsChessCbTool,
            Path::new(&exe),
            3,
            &c,
            |_| {},
        )
        .unwrap();
        eprintln!(
            "CBTool {rel}: {}",
            serde_json::to_string_pretty(&report).unwrap()
        );
        assert_eq!(report.reference_records, 1);
        assert_eq!(report.lanes[0].status, BenchmarkStatus::Scoped);
        assert_eq!(before, fs::read(&source).unwrap());
        assert_eq!(
            report.lanes[1].status,
            BenchmarkStatus::Scoped,
            "{report:?}"
        );
        assert_eq!(report.lanes[1].trials.len(), 3);
        assert!(
            report.lanes[1]
                .trials
                .iter()
                .all(|t| t.digest == report.reference_digest && t.records == 1)
        );
    }
}
