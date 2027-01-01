use plybridge_conversion::{
    Cancel, Format, Outcome, Phase, execute_brett_write, export_brett_receipt, plan_brett_write,
    verify_brett_write,
};
use std::{fs, path::PathBuf};

const SIMPLE: &str = r#"[Event "Synthetic tournament"]
[Site "Test venue"]
[Date "2026.01.01"]
[Round "1"]
[White "Alice"]
[Black "Bob"]
[Result "1-0"]

1. e4 e5 (1... c5 2. Nf3) 2. Nf3 Nc6 1-0
"#;
const RICH: &str = r#"[Event "Synthetic official writer"]
[Site "Test venue"]
[Date "2026.01.01"]
[Round "1"]
[White "Alice"]
[Black "Bob"]
[Result "1-0"]

{Opening note} 1. e4 $1 {Central control} (1. d4 d5 {Alternative position} 2. c4) e5 2. Nf3 Nc6 1-0
"#;

fn helper() -> Option<PathBuf> {
    std::env::var_os("PLYBRIDGE_TEST_BRETT").map(PathBuf::from)
}

fn no_residue(p: &std::path::Path) {
    assert!(fs::read_dir(p).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".plybridge-brett-")
    }));
}

#[test]
fn actual_isolated_brett_output_all_three_and_rich_refusal() {
    let Some(helper) = helper() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.pgn");
    let c = Cancel::default();
    for (index, format, text, count) in [
        (1, Format::ChessBase, RICH, 7),
        (2, Format::ChessBase2, SIMPLE, 4),
        (3, Format::Scid4, RICH, 3),
    ] {
        fs::write(&source, text).unwrap();
        let dest = root.path().join(format!("family-{index}"));
        let plan = plan_brett_write(&source, &dest, format, &helper).unwrap();
        let r = execute_brett_write(plan, &c, |_| {});
        assert_eq!(r.outcome, Outcome::Completed, "{r:#?}");
        assert!(r.staging_residue.is_none());
        let receipt = root.path().join(format!("family-{index}-receipt.json"));
        export_brett_receipt(&receipt, &r).unwrap();
        let bytes = fs::read(&receipt).unwrap();
        let mut expected = serde_json::to_vec_pretty(&r).unwrap();
        expected.push(b'\n');
        assert_eq!(bytes, expected);
        assert!(export_brett_receipt(&receipt, &r).is_err());
        assert_eq!(fs::read(&receipt).unwrap(), bytes);
        fs::remove_file(&receipt).unwrap();
        let v = r.verification.unwrap();
        assert!(v.logical.equal);
        assert_eq!(v.logical.permitted_losses.fields, 0);
        assert_eq!(v.logical.source_records, 1);
        assert_eq!(v.family_members.len(), count);
        assert!(v.family_bytes > 0);
        assert_eq!(v.target_coverage.omitted_annotation_items, 0);
        let independent = verify_brett_write(&source, &dest, format, &c).unwrap();
        assert_eq!(
            independent.logical.destination_digest,
            v.logical.destination_digest
        );
        assert_eq!(fs::read_to_string(&source).unwrap(), text);
        assert!(plan_brett_write(&source, &dest, format, &helper).is_err());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), count);
        no_residue(root.path());
    }
    fs::write(&source, RICH).unwrap();
    let dest = root.path().join("rich-2cbh-refused");
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &helper).unwrap();
    let r = execute_brett_write(p, &c, |_| {});
    assert_eq!(r.outcome, Outcome::Failed, "{r:#?}");
    assert!(!dest.exists());
    assert!(r.staging_residue.is_none());
    assert_eq!(fs::read_to_string(&source).unwrap(), RICH);
    no_residue(root.path());
}

#[test]
fn actual_brett_two_cbh_empty_annotator_never_aliases_a_player() {
    let Some(helper) = helper() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.pgn");
    // More than two distinct player IDs exposed Brett's fixed absent-
    // annotator ID2 as a real name, despite no authored Annotator tag.
    let second = SIMPLE.replace("Alice", "Carol").replace("Bob", "Dmitri");
    let third = SIMPLE.replace("Alice", "Dmitri").replace("Bob", "Alice");
    let original = format!("{SIMPLE}\n{second}\n{third}");
    fs::write(&source, &original).unwrap();
    let dest = root.path().join("multi-player");
    let c = Cancel::default();
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &helper).unwrap();
    let receipt = execute_brett_write(p, &c, |_| {});
    assert_eq!(receipt.outcome, Outcome::Completed, "{receipt:#?}");
    let proof = verify_brett_write(&source, &dest, Format::ChessBase2, &c).unwrap();
    assert!(proof.logical.equal);
    assert_eq!(proof.logical.source_records, 3);
    assert_eq!(proof.logical.permitted_losses.fields, 0);
    assert!(
        !proof
            .target_normalizations
            .native_attribute_fields
            .contains_key("annotator")
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), original);
    let header = dest.join("database.2cbh");
    let mut raw = fs::read(&header).unwrap();
    assert_eq!(raw.len(), 4 * 192);
    let ids =
        |row: &[u8], offset: usize| i64::from_le_bytes(row[offset..offset + 8].try_into().unwrap());
    let (rows, remainder) = raw[192..].as_chunks::<192>();
    assert!(remainder.is_empty(), "complete 2CBH header records");
    for row in rows {
        assert_eq!(ids(row, 0x30), 0, "actual blank player at ID0");
        assert_ne!(ids(row, 0x18), 0, "white player not the blank annotator");
        assert_ne!(ids(row, 0x20), 0, "black player not the blank annotator");
    }
    // The independent verifier must still reject a real player being
    // injected as annotator: do not weaken the admission allowlist.
    let first_player = ids(&raw[192..384], 0x18);
    raw[192 + 0x30..192 + 0x38].copy_from_slice(&first_player.to_le_bytes());
    fs::write(&header, raw).unwrap();
    let error = verify_brett_write(&source, &dest, Format::ChessBase2, &c).unwrap_err();
    assert!(error.message.contains("annotator"), "{error:#?}");
    no_residue(root.path());
}

#[test]
fn actual_brett_no_replace_after_verified_race_and_changed_source() {
    let Some(helper) = helper() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.pgn");
    fs::write(&source, SIMPLE).unwrap();
    let dest = root.path().join("raced");
    let c = Cancel::default();
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &helper).unwrap();
    let r = execute_brett_write(p, &c, |p| {
        if matches!(p.phase, Phase::Finalizing) {
            fs::create_dir(&dest).unwrap();
            fs::write(dest.join("keep"), b"existing").unwrap();
        }
    });
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(r.verification.as_ref().is_some_and(|v| v.logical.equal));
    assert_eq!(fs::read(dest.join("keep")).unwrap(), b"existing");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    no_residue(root.path());
    let changed = root.path().join("changed-source");
    let p = plan_brett_write(&source, &changed, Format::ChessBase2, &helper).unwrap();
    let r = execute_brett_write(p, &c, |p| {
        if matches!(p.phase, Phase::Verifying) {
            fs::write(&source, RICH).unwrap();
        }
    });
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(!changed.exists());
    assert_eq!(fs::read_to_string(&source).unwrap(), RICH);
    no_residue(root.path());
}

#[cfg(unix)]
#[test]
fn fake_helper_incomplete_sidecar_and_cancellation_fail_closed() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.pgn");
    fs::write(&source, SIMPLE).unwrap();
    let tool = root.path().join("fake-writer");
    fs::write(
        &tool,
        "#!/bin/sh\n: > database.2cbh\n: > database.brettann\n",
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let dest = root.path().join("output");
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &tool).unwrap();
    let r = execute_brett_write(p, &Cancel::default(), |_| {});
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(!dest.exists());
    no_residue(root.path());

    fs::write(&tool, "#!/bin/sh\nexec sleep 30\n").unwrap();
    let c = Cancel::default();
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &tool).unwrap();
    let started = std::time::Instant::now();
    let mut cancellation = None;
    let r = execute_brett_write(p, &c, |p| {
        if matches!(p.phase, Phase::Writing) && cancellation.is_none() {
            let signal = c.clone();
            cancellation = Some(std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                signal.cancel();
            }));
        }
    });
    cancellation.expect("child phase").join().unwrap();
    assert_eq!(r.outcome, Outcome::Cancelled);
    assert!(started.elapsed().as_secs() < 5);
    assert!(!dest.exists());
    assert_eq!(fs::read_to_string(&source).unwrap(), SIMPLE);
    no_residue(root.path());
}

#[test]
fn standalone_brett_verification_refuses_wrong_content_and_extra_family_member() {
    let Some(helper) = helper() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.pgn");
    fs::write(&source, SIMPLE).unwrap();
    let dest = root.path().join("family");
    let c = Cancel::default();
    let p = plan_brett_write(&source, &dest, Format::ChessBase2, &helper).unwrap();
    let r = execute_brett_write(p, &c, |_| {});
    assert_eq!(r.outcome, Outcome::Completed, "{r:#?}");
    let other = root.path().join("other.pgn");
    fs::write(
        &other,
        SIMPLE.replace("[White \"Alice\"]", "[White \"Other\"]"),
    )
    .unwrap();
    let mismatch = verify_brett_write(&other, &dest, Format::ChessBase2, &c).unwrap();
    assert!(!mismatch.logical.equal);
    fs::write(dest.join("database.brettann"), b"unexpected").unwrap();
    assert!(verify_brett_write(&source, &dest, Format::ChessBase2, &c).is_err());
    assert_eq!(fs::read_to_string(&source).unwrap(), SIMPLE);
}
