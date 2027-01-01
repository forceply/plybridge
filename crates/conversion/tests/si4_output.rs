use plybridge_conversion::*;
use std::{fs, path::Path};

const PORTABLE: &str = concat!(
    "[Event \"Synthetic tournament\"]\n[Site \"Test venue\"]\n[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"1-0\"]\n[WhiteElo \"2000\"]\n[BlackElo \"1900\"]\n\n",
    "1. e4 $1 (1. d4 d5) e5 2. Nf3 Nc6 1-0\n\n",
    "[Event \"Synthetic tournament\"]\n[Site \"Test venue\"]\n[Date \"2026.01.02\"]\n[Round \"2\"]\n[White \"Bob\"]\n[Black \"Alice\"]\n[Result \"0-1\"]\n\n",
    "1. d4 d5 2. c4 e6 0-1\n"
);
const RICH: &str = concat!(
    "[Event \"Synthetic annotation\"]\n[Site \"Test venue\"]\n[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"A\"]\n[Black \"B\"]\n[Result \"1-0\"]\n\n",
    "{Opening note} 1. e4 $1 {Central control} (1. d4 d5 {Alternative position} 2. c4) e5 2. Nf3 Nc6 1-0\n"
);
fn si4_plan(source: &Path, dest: &Path, policy: Policy) -> Plan {
    plan(source, detect(source).unwrap(), dest, Format::Scid4, policy).unwrap()
}
fn assert_family(dest: &Path) {
    assert_eq!(fs::read_dir(dest).unwrap().count(), 3);
    for name in ["database.si4", "database.sn4", "database.sg4"] {
        assert!(dest.join(name).is_file());
    }
}
#[test]
fn portable_si4_publish_and_standalone_verify() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("source.pgn");
    let dst = td.path().join("result.scid4");
    fs::write(&src, PORTABLE).unwrap();
    let c = Cancel::default();
    let r = execute(si4_plan(&src, &dst, Policy::Strict), &c, |_| {});
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_eq!(r.written_records, 2);
    assert_eq!(r.losses.fields, 0);
    assert_family(&dst);
    assert_eq!(fs::read_to_string(&src).unwrap(), PORTABLE);
    let v = verify(&src, Format::Pgn, &dst, Format::Scid4, Policy::Strict, &c).unwrap();
    assert!(v.equal, "{v:?}");
    assert_eq!(v.digest_schema, "plybridge-si4-portable-v1-sha256");
    let v = verify(
        &src,
        Format::Pgn,
        &dst.join("database.si4"),
        Format::Scid4,
        Policy::Strict,
        &c,
    )
    .unwrap();
    assert!(v.equal);
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 2);
    if let Ok(exe) = std::env::var("PLYBRIDGE_TEST_SCIDPGN") {
        let b = benchmark_scid_export(
            &dst.join("database.si4"),
            Format::Scid4,
            Path::new(&exe),
            1,
            &c,
            |_| {},
        )
        .unwrap();
        eprintln!(
            "Independent official Scid readback: {}",
            serde_json::to_string_pretty(&b).unwrap()
        );
        assert_eq!(b.reference_records, 2);
        assert!(
            b.lanes
                .iter()
                .all(|l| l.status == BenchmarkStatus::Scoped && l.trials.len() == 1)
        );
    }
}
#[test]
fn richer_si4_variations_comments_and_nags() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("rich.pgn");
    let dst = td.path().join("rich.scid4");
    fs::write(&src, RICH).unwrap();
    let c = Cancel::default();
    let r = execute(si4_plan(&src, &dst, Policy::Strict), &c, |_| {});
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_family(&dst);
    assert!(
        verify(&src, Format::Pgn, &dst, Format::Scid4, Policy::Strict, &c)
            .unwrap()
            .equal
    );
    if let Ok(exe) = std::env::var("PLYBRIDGE_TEST_SCIDPGN") {
        let b = benchmark_scid_export(
            &dst.join("database.si4"),
            Format::Scid4,
            Path::new(&exe),
            1,
            &c,
            |_| {},
        )
        .unwrap();
        eprintln!(
            "Independent annotated Scid readback: {}",
            serde_json::to_string_pretty(&b).unwrap()
        );
        assert_eq!(b.reference_records, 1);
        assert_eq!(b.lanes[0].status, BenchmarkStatus::Scoped);
        // The exact external literal-comment output is separately measured;
        // a disagreement must remain invalid and unranked.
        let external = &b.lanes[1];
        assert!(matches!(
            external.status,
            BenchmarkStatus::Scoped | BenchmarkStatus::Invalid
        ));
        if external.status == BenchmarkStatus::Invalid {
            assert!(external.median_seconds.is_none());
        }
    }
    let pgn = td.path().join("readback.pgn");
    let r = execute(
        plan(
            &dst.join("database.si4"),
            Format::Scid4,
            &pgn,
            Format::Pgn,
            Policy::NativeProjection,
        )
        .unwrap(),
        &c,
        |_| {},
    );
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    let t = fs::read_to_string(&pgn).unwrap();
    for expected in [
        "Opening note",
        "Central control",
        "Alternative position",
        "$1",
        "d4 d5",
    ] {
        assert!(t.contains(expected), "{t}");
    }
    assert!(
        verify(&src, Format::Pgn, &pgn, Format::Pgn, Policy::Strict, &c)
            .unwrap()
            .equal
    );
}
#[test]
fn strict_native_refusal_and_explicit_counted_projection() {
    let td = tempfile::tempdir().unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native/classic/synthetic-classic.cbh");
    let dst = td.path().join("classic.scid4");
    let before = fs::read(&src).unwrap();
    let c = Cancel::default();
    assert!(plan(&src, Format::ChessBase, &dst, Format::Scid4, Policy::Strict).is_err());
    let r = execute(
        si4_plan(&src, &dst, Policy::Scid4PortableProjection),
        &c,
        |_| {},
    );
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_family(&dst);
    assert_eq!(r.written_records, 1);
    assert_eq!(r.source_coverage.nonplayable, 1);
    assert!(r.losses.fields > 0);
    assert!(
        verify(
            &src,
            Format::ChessBase,
            &dst,
            Format::Scid4,
            Policy::Scid4PortableProjection,
            &c
        )
        .unwrap()
        .equal
    );
    assert_eq!(fs::read(&src).unwrap(), before);
}
#[test]
fn unsupported_source_features_never_publish() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("unsupported.pgn");
    let dst = td.path().join("fail.scid4");
    let c = Cancel::default();
    for text in [
        "[Result \"1-0\"]\n\n1. {Before e4} e4 e5 1-0",
        "[Variant \"Chess960\"]\n[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/8/RK5R w AH - 0 1\"]\n[Result \"*\"]\n\n1. O-O *",
        "[Result \"1-0\"]\n\n1. e4 {First} {Second} e5 1-0",
        "99... e4 *",
    ] {
        fs::write(&src, text).unwrap();
        let r = execute(si4_plan(&src, &dst, Policy::Strict), &c, |_| {});
        assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
        assert!(r.staging_residue.is_none());
        assert!(!dst.exists());
        assert_eq!(fs::read_to_string(&src).unwrap(), text);
        assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
    }
}
#[test]
fn race_existing_directory_and_cancellation_never_replace() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("source.pgn");
    let dst = td.path().join("race.scid4");
    fs::write(&src, PORTABLE).unwrap();
    let c = Cancel::default();
    let r = execute(si4_plan(&src, &dst, Policy::Strict), &c, |p| {
        if matches!(p.phase, Phase::Finalizing) {
            fs::create_dir(&dst).unwrap();
            fs::write(dst.join("unrelated"), b"keep").unwrap();
        }
    });
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(fs::read(dst.join("unrelated")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1);
    assert!(r.staging_residue.is_none());
    assert!(plan(&src, Format::Pgn, &dst, Format::Scid4, Policy::Strict).is_err());
    assert_eq!(fs::read_to_string(&src).unwrap(), PORTABLE);
    let dst2 = td.path().join("cancel.scid4");
    let body = format!("{PORTABLE}\n\n").repeat(300);
    fs::write(&src, &body).unwrap();
    let c = Cancel::default();
    let r = execute(si4_plan(&src, &dst2, Policy::Strict), &c, |p| {
        if matches!(p.phase, Phase::Writing) && p.records >= 256 {
            c.cancel();
        }
    });
    assert_eq!(r.outcome, Outcome::Cancelled, "{r:?}");
    assert!(!dst2.exists());
    assert_eq!(fs::read_to_string(&src).unwrap(), body);
    assert!(r.staging_residue.is_none());
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 2);
}
#[cfg(unix)]
#[test]
fn existing_dangling_symlink_refused() {
    use std::os::unix::fs::symlink;
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("source.pgn");
    let dest = td.path().join("output.scid4");
    fs::write(&src, PORTABLE).unwrap();
    symlink(td.path().join("missing"), &dest).unwrap();
    assert!(plan(&src, Format::Pgn, &dest, Format::Scid4, Policy::Strict).is_err());
    assert!(dest.symlink_metadata().unwrap().file_type().is_symlink());
}
#[test]
fn plybyte_to_si4_preserves_portable_source() {
    let td = tempfile::tempdir().unwrap();
    let pgn = td.path().join("source.pgn");
    let pbyte = td.path().join("source.pbyte");
    let dst = td.path().join("result.scid4");
    fs::write(&pgn, PORTABLE).unwrap();
    let c = Cancel::default();
    let r = execute(
        plan(&pgn, Format::Pgn, &pbyte, Format::PlyByte, Policy::Strict).unwrap(),
        &c,
        |_| {},
    );
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    let before = fs::read(&pbyte).unwrap();
    let r = execute(si4_plan(&pbyte, &dst, Policy::Strict), &c, |_| {});
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_family(&dst);
    assert!(
        verify(
            &pbyte,
            Format::PlyByte,
            &dst,
            Format::Scid4,
            Policy::Strict,
            &c
        )
        .unwrap()
        .equal
    );
    assert!(
        verify(&pgn, Format::Pgn, &dst, Format::Scid4, Policy::Strict, &c)
            .unwrap()
            .equal
    );
    assert_eq!(fs::read(&pbyte).unwrap(), before);
}
