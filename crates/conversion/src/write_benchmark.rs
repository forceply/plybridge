//! Fresh, disposable SI4 write benchmark. Both lanes include strict source
//! admission, writing, full portable readback verification and finalization.
use crate::{
    Cancel, Format, Logical, Losses, NativeError, Outcome, Phase, Policy, Progress, Receipt,
    Result, SourceCoverage,
    benchmark::{BenchmarkLane, BenchmarkReport, BenchmarkStatus, BenchmarkTrial, process_peak},
    execute, fail, plan, si4_output, validate_coverage, visit_accounted,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const INPUT_LIMIT: u64 = 128 * 1024 * 1024;
const RECORD_LIMIT: u64 = 200_000;
const OUTPUT_LIMIT: u64 = 512 * 1024 * 1024;
const TRIAL_LIMIT: Duration = Duration::from_secs(600);
const MEMBERS: [&str; 3] = ["database.si4", "database.sg4", "database.sn4"];
const ADAPTER: &str = include_str!("scid_write_adapter.tcl");

fn digest_file(p: &Path, cancel: &Cancel) -> Result<(u64, String)> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut b = [0; 65536];
    let mut bytes = 0u64;
    loop {
        cancel.check()?;
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        bytes = bytes
            .checked_add(n as u64)
            .ok_or_else(|| fail("File length overflow"))?;
        h.update(&b[..n]);
    }
    Ok((bytes, format!("{:x}", h.finalize())))
}

fn copy_input(source: &Path, dest: &Path, cancel: &Cancel) -> Result<(u64, String)> {
    let m = source.symlink_metadata()?;
    if !m.file_type().is_file() || m.len() > INPUT_LIMIT {
        return Err(fail(
            "SI4 benchmark requires a regular PGN file of at most 128 MiB",
        ));
    }
    let mut input = File::open(source)?;
    let mut output = File::create_new(dest)?;
    let mut bytes = 0u64;
    let mut b = [0; 65536];
    let mut h = Sha256::new();
    loop {
        cancel.check()?;
        let n = input.read(&mut b)?;
        if n == 0 {
            break;
        }
        bytes = bytes
            .checked_add(n as u64)
            .ok_or_else(|| fail("Input size overflow"))?;
        if bytes > INPUT_LIMIT || bytes > m.len() {
            return Err(fail("Input changed or exceeds 128 MiB"));
        }
        h.update(&b[..n]);
        output.write_all(&b[..n])?;
    }
    if bytes != m.len() || source.metadata()?.len() != bytes {
        return Err(fail("Input changed while copying"));
    }
    output.flush()?;
    Ok((bytes, format!("{:x}", h.finalize())))
}

/// A bounded walk of only an owned trial staging tree. No symlinks,
/// unbounded nested output, or unexpected filesystem object types.
fn staging_bytes(root: &Path) -> Result<u64> {
    fn walk(p: &Path, depth: u8, entries: &mut usize, sum: &mut u64) -> Result<()> {
        if depth > 8 {
            return Err(fail("Unexpected staging depth"));
        }
        for e in fs::read_dir(p)? {
            let e = e?;
            *entries += 1;
            if *entries > 64 {
                return Err(fail("Unexpected staging file count"));
            }
            let m = e.path().symlink_metadata()?;
            if m.file_type().is_dir() {
                walk(&e.path(), depth + 1, entries, sum)?;
            } else if m.file_type().is_file() {
                *sum = sum
                    .checked_add(m.len())
                    .ok_or_else(|| fail("Staging size overflow"))?;
                if *sum > OUTPUT_LIMIT {
                    return Err(fail("SI4 staging exceeded observed 512 MiB bound"));
                }
            } else {
                return Err(fail("Unexpected non-regular staging object"));
            }
        }
        Ok(())
    }
    let mut entries = 0;
    let mut bytes = 0;
    walk(root, 0, &mut entries, &mut bytes)?;
    Ok(bytes)
}

fn family_bytes(folder: &Path) -> Result<u64> {
    if !folder.symlink_metadata()?.file_type().is_dir() || fs::read_dir(folder)?.count() != 3 {
        return Err(fail("Incomplete or unexpected SI4 family"));
    }
    let mut bytes = 0u64;
    for name in MEMBERS {
        let m = folder.join(name).symlink_metadata()?;
        if !m.file_type().is_file() {
            return Err(fail("SI4 family member is not a regular file"));
        }
        bytes = bytes
            .checked_add(m.len())
            .ok_or_else(|| fail("Output size overflow"))?;
    }
    if bytes > OUTPUT_LIMIT {
        return Err(fail("SI4 family exceeded 512 MiB"));
    }
    Ok(bytes)
}

struct RunningChild(Child);
impl Drop for RunningChild {
    fn drop(&mut self) {
        // try_wait also reaps a finished child; the remaining case is owned
        // direct child cancellation or timeout, never a global process kill.
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn run_official(
    exe: &Path,
    script: &Path,
    input: &Path,
    stage: &Path,
    records: u64,
    cancel: &Cancel,
) -> Result<()> {
    fs::create_dir(stage)?;
    let mut child = RunningChild(
        Command::new(exe)
            .arg(script)
            .arg(input)
            .arg(stage.join("database"))
            .arg(records.to_string())
            .current_dir(stage)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    loop {
        cancel.check()?;
        staging_bytes(stage)?;
        if let Some(status) = child.0.try_wait()? {
            if !status.success() {
                return Err(fail(format!(
                    "Scid import exited {status} (warnings, count mismatch or writer error)"
                )));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    family_bytes(stage)?;
    for name in MEMBERS {
        OpenOptions::new()
            .write(true)
            .open(stage.join(name))?
            .sync_all()?;
    }
    Ok(())
}

fn strict_source(input: &Path, cancel: &Cancel) -> Result<(Logical, SourceCoverage, Losses)> {
    let mut logical = Logical::new();
    let mut coverage = SourceCoverage::default();
    let mut losses = Losses::default();
    visit_accounted(input, Format::Pgn, cancel, &mut coverage, |mut record| {
        if logical.count >= RECORD_LIMIT {
            return Err(NativeError::Unsupported(
                "SI4 benchmark source exceeds 200,000 records",
            ));
        }
        si4_output::prepare_source(&mut record, Policy::Strict, &mut losses, logical.count + 1)?;
        logical.add(&record)
    })?;
    validate_coverage(&coverage, Policy::Strict)?;
    if logical.count == 0 || losses.fields != 0 {
        return Err(fail(
            "SI4 benchmark requires nonempty strict portable games",
        ));
    }
    Ok((logical, coverage, losses))
}

/// Independent official installed tkscid comparison (strict PGN only).
/// Each lane creates a complete fresh family inside disposable storage.
pub fn benchmark_si4_write(
    source: &Path,
    executable: &Path,
    runs: usize,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<BenchmarkReport> {
    if !(1..=9).contains(&runs) || !si4_output::available() {
        return Err(fail(
            "SI4 write benchmark unavailable on this platform or invalid trial count",
        ));
    }
    cancel.check()?;
    let source = source.canonicalize()?;
    let source_metadata = source.symlink_metadata()?;
    if !source_metadata.file_type().is_file() || source_metadata.len() > INPUT_LIMIT {
        return Err(fail(
            "SI4 benchmark requires a regular PGN file of at most 128 MiB",
        ));
    }
    if crate::detect(&source)? != Format::Pgn {
        return Err(fail("SI4 write benchmark requires strict PGN input"));
    }
    let exe = executable.canonicalize()?;
    if !exe.is_file() {
        return Err(fail("Select a trusted installed tkscid executable"));
    }
    let (_, exe_sha) = digest_file(&exe, cancel)?;
    let temp = tempfile::Builder::new()
        .prefix("plybridge-si4-write-")
        .tempdir()?;
    let shared = temp.path().join("source.pgn");
    let (source_bytes, source_sha) = copy_input(&source, &shared, cancel)?;
    let (logical, coverage, loss) = strict_source(&shared, cancel)?;
    let (records, digest) = logical.finish();
    let script = temp.path().join("import.tcl");
    fs::write(&script, ADAPTER)?;
    let mut lanes =
        ["ScidVault fresh SI4", "Official Scid tkscid fresh SI4"].map(|driver| BenchmarkLane {
            driver: driver.into(),
            status: BenchmarkStatus::Valid,
            reason: None,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        });
    for n in 0..=runs {
        for j in 0..2 {
            let i = if n % 2 == 0 { j } else { 1 - j };
            if lanes[i].status == BenchmarkStatus::Invalid {
                continue;
            }
            cancel.check()?;
            let trial = tempfile::Builder::new()
                .prefix("trial-")
                .tempdir_in(temp.path())?;
            let input = trial.path().join("source.pgn");
            if copy_input(&shared, &input, cancel)? != (source_bytes, source_sha.clone()) {
                return Err(fail("Shared input changed between trials"));
            }
            // Keep outputs under a separate owned directory so the output
            // bound never counts the common input or Tcl script.
            let work = trial.path().join("work");
            fs::create_dir(&work)?;
            let dest = work.join("output.scid4");
            let t = Instant::now();
            let deadline = Cancel::with_deadline(t + TRIAL_LIMIT);
            let budget = Cancel::default();
            let scoped = cancel.linked(&deadline).linked(&budget);
            let result = (|| -> Result<BenchmarkTrial> {
                let p = plan(&input, Format::Pgn, &dest, Format::Scid4, Policy::Strict)?;
                let receipt = if i == 0 {
                    let r = execute(p, &scoped, |p| {
                        if staging_bytes(&work).is_err() {
                            budget.cancel();
                        }
                        progress(p);
                    });
                    if r.outcome != Outcome::Completed {
                        return Err(fail(format!(
                            "Native SI4 writer failed: {}",
                            r.errors.join("; ")
                        )));
                    }
                    r
                } else {
                    // Both lanes parse and establish exact input proof within
                    // their verified operation. The external writer imports
                    // PGN itself and has independent strict source admission.
                    let (a, source_coverage, losses) = strict_source(&input, &scoped)?;
                    let stage = work.join("staged");
                    progress(Progress {
                        phase: Phase::Writing,
                        total_records: None,
                        records: 0,
                    });
                    run_official(&exe, &script, &input, &stage, records, &scoped)?;
                    let mut r = Receipt {
                        schema_version: 2,
                        plan: p.clone(),
                        outcome: Outcome::Failed,
                        written_records: records,
                        losses,
                        source_coverage,
                        verification: None,
                        errors: vec![],
                        warnings: vec![],
                        staging_residue: None,
                        elapsed_ms: 0,
                        external_execution: None,
                    };
                    si4_output::verify_stage(&p, &stage, a, &mut r, &scoped, &mut progress)?;
                    progress(Progress {
                        phase: Phase::Finalizing,
                        total_records: None,
                        records,
                    });
                    scoped.check()?;
                    si4_output::publish(&stage, &dest, &mut r)?;
                    r.outcome = Outcome::Completed;
                    r
                };
                let v = receipt
                    .verification
                    .ok_or_else(|| fail("Missing independent readback proof"))?;
                if !v.equal
                    || v.source_records != records
                    || v.destination_records != records
                    || v.source_digest != digest
                    || v.destination_digest != digest
                    || v.source_coverage != coverage
                    || v.permitted_losses != loss
                {
                    return Err(fail(
                        "SI4 output does not match exact original portable source",
                    ));
                }
                let bytes = family_bytes(&dest)?;
                scoped.check()?;
                let elapsed = t.elapsed().as_secs_f64();
                // Isolation check outside timing on both disposable copies;
                // the authoritative shared source is never passed to Scid.
                if digest_file(&input, cancel)? != (source_bytes, source_sha.clone()) {
                    return Err(fail("Trial modified its input"));
                }
                Ok(BenchmarkTrial {
                    elapsed_seconds: elapsed,
                    records,
                    digest: digest.clone(),
                    source_coverage: coverage.clone(),
                    output_bytes: Some(bytes),
                })
            })();
            cancel.check()?;
            match result {
                Ok(v) => {
                    if n != 0 {
                        lanes[i].trials.push(v);
                    }
                }
                Err(e) => {
                    lanes[i].status = BenchmarkStatus::Invalid;
                    lanes[i].reason =
                        Some(if budget.check().is_err() || deadline.check().is_err() {
                            "Trial exceeded 512 MiB staging or 10-minute bound".into()
                        } else {
                            e.to_string()
                        });
                    lanes[i].trials.clear();
                }
            }
            // Refuse further trials if owned cleanup failed, rather than
            // accumulating staging files on disk.
            trial.close()?;
        }
    }
    if digest_file(&source, cancel)? != (source_bytes, source_sha.clone()) {
        return Err(fail(
            "Original PGN changed during benchmark; no timings admitted",
        ));
    }
    for lane in &mut lanes {
        if lane.status != BenchmarkStatus::Valid {
            continue;
        }
        let mut times: Vec<_> = lane.trials.iter().map(|t| t.elapsed_seconds).collect();
        times.sort_by(f64::total_cmp);
        let mid = times.len() / 2;
        let med = if times.len().is_multiple_of(2) {
            (times[mid - 1] + times[mid]) / 2.
        } else {
            times[mid]
        };
        lane.median_seconds = Some(med);
        lane.records_per_second = Some(records as f64 / med.max(f64::EPSILON));
    }
    Ok(BenchmarkReport {
        schema_version: 2, format: Format::Pgn,
        operation: "Strict PGN → fresh SI4 (verified end-to-end write)".into(),
        selected_file_bytes: source_bytes,
        source_scope: format!("Complete strict portable input SHA256 {source_sha}; <=128 MiB, <=200,000 records; per-trial copy, no original path supplied to child; <=512 MiB observed staging, 10-minute deadline; no outputs retained."),
        warmups: 1, order: "One warmup each, alternating lane order; warm filesystem cache; source copy and final input integrity check untimed; complete writer, digest/readback, sync and no-replace family finalization timed. Native admission fused with streaming; Scid requires separate strict admission scan and imports in subprocess, including startup and 1-ms polling.".into(),
        peak_process_rss_kib: process_peak(),
        memory_scope: "Parent high-water RSS only (Linux); external child RSS unavailable, not a memory ranking. Staging limit polled/cooperative, not an OS disk quota.".into(),
        digest_schema: si4_output::DIGEST_SCHEMA.into(),
        reference_executable_sha256: Some(exe_sha), reference_companion_sha256: None,
        reference_configuration: Some(format!("Independent Tcl API adapter SHA256 {:x}; sc_base create SCID4 + import + close, reject warnings/count mismatch. Trusted caller-selected tkscid; no GPL code linked, no download, no version claim inferred from name.", Sha256::digest(ADAPTER.as_bytes()))),
        permitted_projection_losses: Some(loss), reference_digest: digest,
        reference_records: records, reference_coverage: coverage, lanes: lanes.into(),
    })
}
