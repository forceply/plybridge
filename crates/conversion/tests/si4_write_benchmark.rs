use plybridge_conversion::{BenchmarkStatus, Cancel, benchmark_si4_write};
use std::{fs, path::Path};

const RICH: &str = concat!(
    "[Event \"Independent write fixture\"]\n[Site \"Test venue\"]\n",
    "[Date \"2026.01.01\"]\n[Round \"1\"]\n[White \"Alice\"]\n[Black \"Bob\"]\n[Result \"1-0\"]\n\n",
    "{Opening note} 1. e4 $1 {Central control} (1. d4 d5 {Alternative position} 2. c4) e5 2. Nf3 Nc6 1-0\n"
);

#[test]
fn actual_official_si4_write_when_installed() {
    let Ok(exe) = std::env::var("PLYBRIDGE_TEST_TKSCID") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    fs::write(&source, RICH).unwrap();
    let b = benchmark_si4_write(&source, Path::new(&exe), 2, &Cancel::default(), |_| {}).unwrap();
    eprintln!(
        "Official SI4 writer: {}",
        serde_json::to_string_pretty(&b).unwrap()
    );
    assert_eq!(b.reference_records, 1);
    assert_eq!(b.digest_schema, "plybridge-si4-portable-v1-sha256");
    assert!(
        b.lanes
            .iter()
            .all(|l| l.status == BenchmarkStatus::Valid && l.trials.len() == 2),
        "{b:?}"
    );
    for lane in b.lanes {
        assert!(lane.median_seconds.is_some());
        assert!(lane.trials.iter().all(|t| t.digest == b.reference_digest
            && t.records == 1
            && t.output_bytes.unwrap() > 0));
    }
    assert_eq!(fs::read_to_string(&source).unwrap(), RICH);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn bogus_success_or_mutating_reference_is_never_ranked() {
    use plybridge_conversion::{BenchmarkReport, export_benchmark_receipt};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    fs::write(&source, RICH).unwrap();
    for (name, body) in [
        ("empty", "#!/bin/sh\nexit 0\n"),
        (
            "mutates-copy",
            "#!/bin/sh\nprintf 'changed' > \"$2\"\nexit 0\n",
        ),
        (
            "fake-family",
            "#!/bin/sh\nprintf no > \"$3.si4\"\nprintf no > \"$3.sg4\"\nprintf no > \"$3.sn4\"\nexit 0\n",
        ),
    ] {
        let exe = dir.path().join(name);
        fs::write(&exe, body).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let b = benchmark_si4_write(&source, &exe, 1, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(b.lanes[0].status, BenchmarkStatus::Valid, "{b:?}");
        assert_eq!(b.lanes[1].status, BenchmarkStatus::Invalid, "{b:?}");
        assert!(b.lanes[1].median_seconds.is_none() && b.lanes[1].trials.is_empty());
        // Even invalid independent writer lanes are exported exactly, never
        // converted to speed claims or silently omitted.
        let path = dir.path().join(format!("{name}-receipt.json"));
        export_benchmark_receipt(&path, &b).unwrap();
        let bytes = fs::read(&path).unwrap();
        let mut expected = serde_json::to_vec_pretty(&b).unwrap();
        expected.push(b'\n');
        assert_eq!(bytes, expected);
        let reopened: BenchmarkReport = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reopened.reference_digest, b.reference_digest);
        assert_eq!(reopened.lanes[0].status, BenchmarkStatus::Valid);
        assert_eq!(reopened.lanes[1].status, BenchmarkStatus::Invalid);
        assert!(reopened.lanes[1].median_seconds.is_none());
        assert!(reopened.lanes[1].trials.is_empty());
        assert_eq!(reopened.lanes[1].reason, b.lanes[1].reason);
        assert!(export_benchmark_receipt(&path, &b).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read_to_string(&source).unwrap(), RICH);
    }
}

#[cfg(unix)]
#[test]
fn oversized_input_is_rejected_before_writing() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("too-large.pgn");
    let mut f = fs::File::create(&source).unwrap();
    f.write_all(RICH.as_bytes()).unwrap();
    f.set_len(128 * 1024 * 1024 + 1).unwrap();
    let err = benchmark_si4_write(
        &source,
        Path::new("/bin/false"),
        1,
        &Cancel::default(),
        |_| {},
    )
    .unwrap_err();
    assert!(err.message.contains("128 MiB"), "{err:?}");
}

#[cfg(unix)]
#[test]
fn cancellation_interrupts_owned_child() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.pgn");
    fs::write(&source, RICH).unwrap();
    let exe = dir.path().join("slow");
    // Marker outside disposable trial but inside test-owned directory.
    let marker = dir.path().join("started");
    let marker_arg = marker.to_str().unwrap().replace('\'', "'\\''");
    fs::write(
        &exe,
        format!("#!/bin/sh\nprintf '%s' $$ > '{marker_arg}'\nexec sleep 30\n"),
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let cancel = Cancel::default();
    let c = cancel.clone();
    let worker = std::thread::spawn(move || benchmark_si4_write(&source, &exe, 1, &c, |_| {}));
    let start = Instant::now();
    while !marker.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = marker.exists();
    cancel.cancel();
    let err = worker.join().unwrap().unwrap_err();
    assert!(started, "external child did not start");
    assert!(err.cancelled, "{err:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
    #[cfg(target_os = "linux")]
    {
        let pid = fs::read_to_string(&marker).unwrap();
        assert!(
            !Path::new("/proc").join(pid).exists(),
            "direct child was not reaped"
        );
    }
}
