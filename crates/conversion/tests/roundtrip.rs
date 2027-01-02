use plybridge_conversion::*;
use std::{fs, path::Path};
fn fixture(path: &Path) {
    fs::write(path, include_bytes!("fixtures/annotated.pgn")).unwrap();
}
fn convert(a: &Path, b: &Path, cancel: &Cancel) -> Receipt {
    execute(
        plan(
            a,
            detect(a).unwrap(),
            b,
            destination_format(b).unwrap(),
            Policy::Strict,
        )
        .unwrap(),
        cancel,
        |_| {},
    )
}
#[test]
fn real_native_roundtrip_and_golden_expectations() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("games.pgn");
    let database = dir.path().join("games.pbyte");
    let export = dir.path().join("export.pgn");
    fixture(&source);
    let before = fs::read(&source).unwrap();
    let c = Cancel::default();
    let preview = inspect(&source, Format::Pgn, 1, &c).unwrap();
    assert_eq!(preview.preview[0].white.as_deref(), Some("Alice Example"));
    assert_eq!(preview.preview[0].plies, 4);
    assert!(!preview.preview_complete);
    let receipt = convert(&source, &database, &c);
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert_eq!(receipt.written_records, 3);
    let db_before = fs::read(&database).unwrap();
    let db = plybyte::NativeDatabase::open_read_only(&database, Default::default()).unwrap();
    db.read(&c, |s| {
        assert_eq!(s.count()?, 3);
        let g = s.game(plybyte::GameId(1))?;
        assert_eq!(
            g.header.tags.get("CustomTag").map(String::as_str),
            Some("retained")
        );
        assert_eq!(g.header.white_elo, plybyte::Fact::Value(2100));
        assert_eq!(g.line.initial_comments, ["opening note"]);
        let n = &g.line.moves[0];
        assert_eq!(n.annotation.before, ["before e4"]);
        assert_eq!(n.annotation.after, ["after e4"]);
        assert_eq!(n.annotation.nags, [1]);
        assert_eq!(n.alternatives.len(), 1);
        assert_eq!(
            n.alternatives[0].moves[1].alternatives[0].moves[0]
                .annotation
                .nags,
            [5]
        );
        assert_eq!(
            s.game(plybyte::GameId(2))?.start.board()?.fullmove_number(),
            42
        );
        assert_eq!(s.game(plybyte::GameId(3))?.line.moves.len(), 0);
        Ok(())
    })
    .unwrap();
    db.close();
    let receipt = convert(&database, &export, &c);
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:?}");
    assert!(
        verify(
            &source,
            Format::Pgn,
            &export,
            Format::Pgn,
            Policy::Strict,
            &c
        )
        .unwrap()
        .equal
    );
    assert_eq!(fs::read(&source).unwrap(), before);
    assert_eq!(fs::read(&database).unwrap(), db_before);
    assert!(fs::read_to_string(&export).unwrap().contains("{after e4}"));
}
#[test]
fn progress_totals_describe_only_the_verified_phase() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("games.pgn");
    let database = dir.path().join("games.pbyte");
    fixture(&source);
    let mut updates = Vec::new();
    let p = plan(
        &source,
        Format::Pgn,
        &database,
        Format::PlyByte,
        Policy::Strict,
    )
    .unwrap();
    let receipt = execute(p, &Cancel::default(), |p| updates.push(p));
    assert_eq!(receipt.outcome, Outcome::Completed);
    assert_eq!(receipt.written_records, 3);
    let verification: Vec<_> = updates
        .iter()
        .filter(|p| matches!(p.phase, Phase::Verifying))
        .collect();
    assert_eq!(verification.first().unwrap().records, 0);
    assert_eq!(verification.last().unwrap().records, 3);
    assert!(verification.iter().all(|p| p.total_records == Some(3)));
    assert!(
        updates
            .iter()
            .filter(|p| !matches!(p.phase, Phase::Verifying))
            .all(|p| p.total_records.is_none())
    );
}
#[test]
fn malformed_unsupported_cancellation_and_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("bad.pgn");
    let dest = dir.path().join("out.pbyte");
    let c = Cancel::default();
    for bad in [
        "99... e4 *",
        "1. e4 (2. d4) e5 *",
        "1. e4",
        "[Variant \"Atomic\"]\n\n*",
        "1. e4 (1. d4 *",
    ] {
        fs::write(&source, bad).unwrap();
        assert_eq!(convert(&source, &dest, &c).outcome, Outcome::Failed);
        assert!(!dest.exists());
    }
    fixture(&source);
    let plan_before = plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).unwrap();
    fs::write(&dest, "existing").unwrap();
    assert_eq!(execute(plan_before, &c, |_| {}).outcome, Outcome::Failed);
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
    fs::remove_file(&dest).unwrap();
    let p = plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).unwrap();
    let receipt = execute(p, &c, |p| {
        if matches!(p.phase, Phase::Verifying) {
            c.cancel();
        }
    });
    assert_eq!(receipt.outcome, Outcome::Cancelled);
    assert!(!dest.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn empty_and_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.pgn");
    let b = dir.path().join("b.pbyte");
    let c = Cancel::default();
    fs::write(&a, "").unwrap();
    let r = convert(&a, &b, &c);
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_eq!(r.written_records, 0);
    fs::write(&a, "1. e4 *").unwrap();
    assert!(
        !verify(&a, Format::Pgn, &b, Format::PlyByte, Policy::Strict, &c)
            .unwrap()
            .equal
    );
}
#[test]
fn finalization_race_does_not_replace() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.pgn");
    let b = dir.path().join("b.pbyte");
    fixture(&a);
    let p = plan(&a, Format::Pgn, &b, Format::PlyByte, Policy::Strict).unwrap();
    let r = execute(p, &Cancel::default(), |p| {
        if matches!(p.phase, Phase::Finalizing) {
            fs::write(&b, b"racing writer").unwrap();
        }
    });
    assert_eq!(r.outcome, Outcome::Failed);
    assert_eq!(fs::read(&b).unwrap(), b"racing writer");
}

#[test]
fn chess960_null_move_and_underpromotion_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("variants.pgn");
    let database = dir.path().join("variants.pbyte");
    let output = dir.path().join("export.pgn");
    // Independently authored legal examples; expected facts are explicit.
    fs::write(
        &source,
        concat!(
            "[Event \"Chess960 castling\"]\n[Variant \"Chess960\"]\n[SetUp \"1\"]\n",
            "[FEN \"4k3/8/8/8/8/8/8/RK5R w AH - 0 1\"]\n[Result \"*\"]\n\n1. O-O *\n\n",
            "[Event \"Analysis null move\"]\n[Result \"*\"]\n\n1. e4 -- 2. Nf3 *\n\n",
            "[Event \"Underpromotion\"]\n[SetUp \"1\"]\n",
            "[FEN \"4k3/P7/8/8/8/8/8/4K3 w - - 0 1\"]\n[Result \"*\"]\n\n1. a8=N *\n"
        ),
    )
    .unwrap();
    let c = Cancel::default();
    let r = convert(&source, &database, &c);
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    let db = plybyte::NativeDatabase::open_read_only(&database, Default::default()).unwrap();
    db.read(&c, |s| {
        let g = s.game(plybyte::GameId(1))?;
        assert!(g.start.board()?.is_chess960());
        assert_eq!(g.line.moves.len(), 1);
        let g = s.game(plybyte::GameId(2))?;
        // Native null word is all bits set (see GigaChess moves2 contract).
        assert_eq!(g.line.moves[1].word, 0xffff);
        assert_eq!(s.game(plybyte::GameId(3))?.line.moves[0].word >> 12, 1);
        Ok(())
    })
    .unwrap();
    db.close();
    let r = convert(&database, &output, &c);
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert!(
        verify(
            &source,
            Format::Pgn,
            &output,
            Format::Pgn,
            Policy::Strict,
            &c
        )
        .unwrap()
        .equal
    );
    let text = fs::read_to_string(output).unwrap();
    assert!(text.contains("O-O") && text.contains("--") && text.contains("a8=N"));
}

#[test]
fn explicit_entity_id_loss_is_bounded_and_verified() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pbyte");
    let dest = dir.path().join("dest.pgn");
    let c = Cancel::default();
    let db = plybyte::NativeDatabase::create(
        &source,
        plybyte::ProfileOptions::COMPACT,
        Default::default(),
    )
    .unwrap();
    let mut game = None;
    plybyte::pgn::read_pgn(
        "[White \"Named\"]\n[Black \"Other\"]\n\n1. e4 *".as_bytes(),
        &c,
        |g| {
            game = Some(g);
            Ok(())
        },
    )
    .unwrap();
    let mut game = game.unwrap();
    game.header.white.id = Some(plybyte::EntityId(42));
    game.header.black.id = Some(plybyte::EntityId(43));
    db.commit(
        db.snapshot_id().unwrap(),
        vec![plybyte::Mutation::Insert(game)],
        &c,
    )
    .unwrap();
    db.close();
    let bytes = fs::read(&source).unwrap();
    let r = convert(&source, &dest, &c);
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(!dest.exists());
    let p = plan(
        &source,
        Format::PlyByte,
        &dest,
        Format::Pgn,
        Policy::DropEntityIds,
    )
    .unwrap();
    let r = execute(p, &c, |_| {});
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    assert_eq!(
        (
            r.losses.records,
            r.losses.fields,
            r.losses.white_ids,
            r.losses.black_ids
        ),
        (1, 2, 1, 1)
    );
    assert_eq!(r.losses.examples, ["Record 1: white, black"]);
    assert!(r.verification.unwrap().equal);
    assert!(
        !verify(
            &source,
            Format::PlyByte,
            &dest,
            Format::Pgn,
            Policy::Strict,
            &c
        )
        .unwrap()
        .equal
    );
    assert_eq!(
        verify(
            &source,
            Format::PlyByte,
            &dest,
            Format::Pgn,
            Policy::DropEntityIds,
            &c
        )
        .unwrap()
        .permitted_losses
        .fields,
        2
    );
    assert_eq!(fs::read(&source).unwrap(), bytes);
}

#[test]
fn native_only_facts_remain_unsupported_even_with_loss_consent() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pbyte");
    let dest = dir.path().join("dest.pgn");
    let c = Cancel::default();
    let db = plybyte::NativeDatabase::create(
        &source,
        plybyte::ProfileOptions::COMPACT,
        Default::default(),
    )
    .unwrap();
    plybyte::pgn::read_pgn("1. e4 *".as_bytes(), &c, |game| {
        let mut attributes = plybyte::records::RecordAttributes::authored(&game)?;
        attributes.annotator = Some("Native-only fact".into());
        db.commit(
            db.snapshot_id()?,
            vec![plybyte::Mutation::InsertRecord(
                plybyte::records::PlayableRecord { game, attributes },
            )],
            &c,
        )?;
        Ok(())
    })
    .unwrap();
    db.close();
    let p = plan(
        &source,
        Format::PlyByte,
        &dest,
        Format::Pgn,
        Policy::DropEntityIds,
    )
    .unwrap();
    let r = execute(p, &c, |_| {});
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(!dest.exists());
    assert_eq!(r.losses.fields, 0);
}

#[test]
fn content_detection_alias_conflicts_and_bounded_preview() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("no-extension");
    let dest = dir.path().join("out.pbyte");
    fs::write(&source, "1. e4 *\n".repeat(500)).unwrap();
    let c = Cancel::default();
    assert_eq!(detect(&source).unwrap(), Format::Pgn);
    let preview = inspect(&source, Format::Pgn, 1000, &c).unwrap();
    assert_eq!(preview.preview.len(), 200);
    assert_eq!(preview.record_count, None);
    assert!(!preview.preview_complete);
    assert!(
        plan(
            &source,
            Format::Pgn,
            &source,
            Format::PlyByte,
            Policy::Strict
        )
        .is_err()
    );
    fs::hard_link(&source, &dest).unwrap();
    assert!(plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).is_err());
    fs::remove_file(&dest).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, &dest).unwrap();
        assert!(plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).is_err());
        fs::remove_file(&dest).unwrap();
        std::os::unix::fs::symlink(dir.path().join("missing"), &dest).unwrap();
        assert!(plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).is_err());
        fs::remove_file(&dest).unwrap();
    }
    let r = convert(&source, &dest, &c);
    assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
    let native = dir.path().join("renamed.pgn");
    fs::rename(&dest, &native).unwrap();
    assert_eq!(detect(&native).unwrap(), Format::PlyByte);
    // The released 0.4 native driver requires its authoritative .pbyte extension.
    // Detect the content, but refuse differently named files rather than creating
    // aliases/sidecars or silently treating the source as PGN.
    assert!(inspect(&native, Format::PlyByte, 1, &c).is_err());
    fs::rename(&native, &dest).unwrap();
    assert_eq!(
        inspect(&dest, Format::PlyByte, 1, &c).unwrap().record_count,
        Some(500)
    );
}

#[test]
fn partial_staging_failure_and_cancel_after_first_batch() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    let dest = dir.path().join("dest.pbyte");
    let c = Cancel::default();
    fs::write(&source, format!("{}1. e4", "1. e4 *\n".repeat(129))).unwrap();
    let r = convert(&source, &dest, &c);
    assert_eq!(r.outcome, Outcome::Failed);
    assert_eq!(r.written_records, 128);
    assert!(!dest.exists());
    assert!(r.staging_residue.is_none());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    fs::write(&source, "1. e4 *\n".repeat(300)).unwrap();
    let p = plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).unwrap();
    let r = execute(p, &c, |p| {
        if matches!(p.phase, Phase::Writing) && p.records >= 128 {
            c.cancel();
        }
    });
    assert_eq!(r.outcome, Outcome::Cancelled);
    assert_eq!(r.written_records, 128);
    assert!(!dest.exists());
    assert!(r.staging_residue.is_none());
}

#[test]
fn large_payload_batches_remain_bounded_and_cancel_without_publish() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    let dest = dir.path().join("dest.pbyte");
    let record = format!("1. e4 {{{}}} *\n", "x".repeat(65536));
    fs::write(&source, record.repeat(100)).unwrap();
    let c = Cancel::default();
    let p = plan(&source, Format::Pgn, &dest, Format::PlyByte, Policy::Strict).unwrap();
    let r = execute(p, &c, |p| {
        if matches!(p.phase, Phase::Writing) && p.records > 0 {
            c.cancel();
        }
    });
    assert_eq!(r.outcome, Outcome::Cancelled, "{r:?}");
    assert!(r.written_records > 0 && r.written_records < 100, "{r:?}");
    assert!(!dest.exists());
    assert!(r.staging_residue.is_none());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn receipt_export_is_non_replacing() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    let dest = dir.path().join("dest.pbyte");
    let receipt = dir.path().join("receipt.json");
    fixture(&source);
    let r = convert(&source, &dest, &Cancel::default());
    assert_eq!(r.outcome, Outcome::Completed);
    export_receipt(&receipt, &r).unwrap();
    let bytes = fs::read(&receipt).unwrap();
    let mut expected = serde_json::to_vec_pretty(&r).unwrap();
    expected.push(b'\n');
    assert_eq!(bytes, expected);
    let parsed: Receipt = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed.outcome, Outcome::Completed);
    assert!(export_receipt(&receipt, &r).is_err());
    assert_eq!(fs::read(&receipt).unwrap(), bytes);
}

#[test]
fn incorrect_explicit_move_indicators_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("bad.pgn");
    let b = dir.path().join("output.pbyte");
    let c = Cancel::default();
    for bad in ["99... e4 *", "1. e4 (2. d4) e5 *", "1. e4 -- 3. Nf3 *"] {
        fs::write(&a, bad).unwrap();
        let r = convert(&a, &b, &c);
        assert_eq!(r.outcome, Outcome::Failed);
        assert!(
            r.errors.iter().any(|e| e.contains("move indicator")),
            "{r:?}"
        );
        assert!(!b.exists());
    }
}

#[test]
fn benchmark_receipt_retains_exact_report_and_never_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    fixture(&source);
    let before = fs::read(&source).unwrap();
    let report = benchmark_read(&source, Format::Pgn, 1, &Cancel::default(), |_| {}).unwrap();
    let destination = dir.path().join("read-benchmark.json");
    export_benchmark_receipt(&destination, &report).unwrap();
    let bytes = fs::read(&destination).unwrap();
    let mut expected = serde_json::to_vec_pretty(&report).unwrap();
    expected.push(b'\n');
    assert_eq!(bytes, expected);
    let reopened: BenchmarkReport = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reopened.schema_version, report.schema_version);
    assert_eq!(reopened.reference_digest, report.reference_digest);
    assert_eq!(reopened.reference_records, report.reference_records);
    assert_eq!(reopened.lanes.len(), report.lanes.len());
    for (actual, original) in reopened.lanes.iter().zip(&report.lanes) {
        assert_eq!(actual.status, original.status);
        assert_eq!(actual.reason, original.reason);
    }
    assert!(export_benchmark_receipt(&source, &report).is_err());
    assert_eq!(fs::read(&source).unwrap(), before);
    assert!(export_benchmark_receipt(&destination, &report).is_err());
    assert_eq!(fs::read(&destination).unwrap(), bytes);
}
