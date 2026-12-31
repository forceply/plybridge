use plybridge_conversion::*;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn source(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native")
        .join(rel)
}
fn family(p: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(p.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| (p.clone(), fs::read(p).unwrap()))
        .collect()
}
#[test]
fn real_optional_cbtool_conversion() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_CBTOOL") else {
        return;
    };
    let td = tempfile::tempdir().unwrap();
    let c = Cancel::default();
    for (rel, format) in [
        ("classic/synthetic-classic.cbh", Format::ChessBase),
        ("modern/synthetic-modern.2cbh", Format::ChessBase2),
    ] {
        let src = source(rel);
        let before = family(&src);
        let dst = td.path().join(format!("result-{}.pgn", format.extension()));
        let p = plan(&src, format, &dst, Format::Pgn, Policy::NativeProjection).unwrap();
        let r = execute_cbtool(p, Path::new(&exe), &c, |_| {});
        eprintln!("CBTool verified conversion: {r:?}");
        assert_eq!(r.outcome, Outcome::Completed, "{r:?}");
        assert!(r.verification.as_ref().unwrap().equal);
        assert_eq!(r.written_records, 1);
        assert_eq!(
            r.external_execution
                .as_ref()
                .unwrap()
                .executable_sha256
                .len(),
            64
        );
        assert!(r.external_execution.as_ref().unwrap().source_family_bytes > 0);
        assert_eq!(family(&src), before);
        assert!(
            verify(
                &src,
                format,
                &dst,
                Format::Pgn,
                Policy::NativeProjection,
                &c
            )
            .unwrap()
            .equal
        );
        assert!(plan(&src, format, &dst, Format::Pgn, Policy::NativeProjection).is_err());
        let raced = td.path().join(format!("race-{}.pgn", format.extension()));
        let p = plan(&src, format, &raced, Format::Pgn, Policy::NativeProjection).unwrap();
        let r = execute_cbtool(p, Path::new(&exe), &c, |p| {
            if matches!(p.phase, Phase::Finalizing) {
                fs::write(&raced, b"unrelated file").unwrap();
            }
        });
        assert_eq!(r.outcome, Outcome::Failed);
        assert!(r.verification.as_ref().unwrap().equal);
        assert_eq!(fs::read(&raced).unwrap(), b"unrelated file");
        assert!(r.staging_residue.is_none());
        assert_eq!(family(&src), before);
    }
}
#[cfg(unix)]
#[test]
fn bad_external_output_and_cancellation_fail_closed() {
    use std::os::unix::fs::PermissionsExt;
    let td = tempfile::tempdir().unwrap();
    let src = source("classic/synthetic-classic.cbh");
    let before = family(&src);
    let c = Cancel::default();
    let dst = td.path().join("new.pgn");
    let exe = td.path().join("mock-cbtool");
    fn install(exe: &Path, text: &str) {
        fs::write(exe, text).unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    // A valid but wrong PGN, empty output, then no output despite exit zero.
    for script in [
        "#!/bin/sh\nprintf '1. d4 d5 *\\n' > \"$6\"\n",
        "#!/bin/sh\n: > \"$6\"\n",
        "#!/bin/sh\nexit 0\n",
        "#!/bin/sh\nexit 42\n",
    ] {
        install(&exe, script);
        let p = plan(
            &src,
            Format::ChessBase,
            &dst,
            Format::Pgn,
            Policy::NativeProjection,
        )
        .unwrap();
        let r = execute_cbtool(p, &exe, &c, |_| {});
        assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
        assert!(!dst.exists());
        assert!(r.staging_residue.is_none());
        assert_eq!(family(&src), before);
    }
    install(&exe, "#!/bin/sh\nexec sleep 60\n");
    let cancel = c.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        cancel.cancel();
    });
    let p = plan(
        &src,
        Format::ChessBase,
        &dst,
        Format::Pgn,
        Policy::NativeProjection,
    )
    .unwrap();
    let t = std::time::Instant::now();
    let r = execute_cbtool(p, &exe, &c, |_| {});
    thread.join().unwrap();
    assert_eq!(r.outcome, Outcome::Cancelled, "{r:?}");
    assert!(t.elapsed().as_secs() < 10);
    assert!(!dst.exists());
    assert!(r.staging_residue.is_none());
    assert_eq!(family(&src), before);
    let wrong_format = td.path().join("not-supported.pbyte");
    let p = plan(
        &src,
        Format::ChessBase,
        &wrong_format,
        Format::PlyByte,
        Policy::NativeProjection,
    )
    .unwrap();
    let r = execute_cbtool(p, &exe, &Cancel::default(), |_| {});
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(r.external_execution.is_none());
    assert!(!wrong_format.exists());
    assert_eq!(fs::read_dir(td.path()).unwrap().count(), 1);
}
