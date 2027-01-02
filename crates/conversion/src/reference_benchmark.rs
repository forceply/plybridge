//! External reference executables are explicit user-selected trust boundaries.
//! No provider code is linked, no downloads, no original source paths passed.
use crate::{
    Cancel, Format, Logical, Losses, NativeError, Phase, Policy, Progress, Result, SourceCoverage,
    benchmark::{BenchmarkLane, BenchmarkReport, BenchmarkStatus, BenchmarkTrial, process_peak},
    fail, project, verify, visit_accounted,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const MAX_COPY: u64 = 1024 * 1024 * 1024;
const MAX_OUTPUT: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceBackend {
    OfficialScid,
    PgnExtract,
    OsChessCbTool,
    Brett,
}
impl ReferenceBackend {
    pub fn supports(self, format: Format) -> bool {
        match self {
            Self::OfficialScid => matches!(format, Format::Scid3 | Format::Scid4),
            Self::PgnExtract => format == Format::Pgn,
            Self::OsChessCbTool => matches!(format, Format::ChessBase | Format::ChessBase2),
            Self::Brett => matches!(
                format,
                Format::Pgn
                    | Format::ChessBase
                    | Format::ChessBase2
                    | Format::Scid3
                    | Format::Scid4
            ),
        }
    }
    fn configuration(self) -> String {
        match self {
            Self::OfficialScid=>"Official scidpgn all-game default export; no forced thread or data settings".into(),
            Self::PgnExtract=>"PGN-extract --quiet (diagnostic suppression only); no repair or drop flags; strict literal comment fidelity".into(),
            Self::Brett=> "Isolated MIT Brett 0.3.5 bc6a4104; export-pgn default indexed reader; CBH move table ancestry acknowledged; 2CBH generation 0x26 only and no annotations or .brettann sidecar".into(),
            Self::OsChessCbTool=>{
                let threads=match std::env::var("CBTOOL_THREADS"){
                    Ok(v)=>v.parse::<usize>().ok().filter(|n|*n>0).map_or("caller setting not recognized".into(),|n|n.to_string()),
                    Err(_)=>"upstream default (one worker per CPU)".into(),
                };
                format!("CBTool pgn --lang en --out; all games; CBTOOL_THREADS={threads}; no forced throttling")
            }
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::OfficialScid => "official Scid scidpgn",
            Self::PgnExtract => "PGN-extract",
            Self::OsChessCbTool => "oschess CBTool",
            Self::Brett => "Brett independent format helper",
        }
    }
}

fn sha_file(path: &Path, cancel: &Cancel) -> Result<String> {
    let mut h = Sha256::new();
    let mut f = File::open(path)?;
    let mut buf = [0u8; 65536];
    loop {
        cancel.check()?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

fn family_members(source: &Path, format: Format) -> Result<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    let allowed: &[&str] = match format {
        Format::Pgn => {
            out.insert("pgn".into(), source.into());
            return Ok(out);
        }
        Format::Scid3 => &["si3", "sg3", "sn3"],
        Format::Scid4 => &["si4", "sg4", "sn4"],
        // Native family extension contract: released MIT CBVault 0.10.1
        // bridge/mod.rs, including supported auxiliary metadata members.
        Format::ChessBase => &[
            "cbh", "cbg", "cba", "cbp", "cbt", "cbc", "cbs", "cbe", "cbj", "cbl", "cbtt", "cbm",
            "flags", "cit", "cib", "cit2", "cib2", "cbb", "cbgi",
        ],
        Format::ChessBase2 => &["2cbh", "2cbg", "2cba", "2lid", "2lgd", "2lcd"],
        _ => return Err(fail("No external export reference for this format")),
    };
    let stem = source
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or_else(|| fail("External benchmark requires UTF-8 family filenames"))?;
    let dir = source
        .parent()
        .ok_or_else(|| fail("Source family parent missing"))?;
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if !p
            .file_stem()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(stem))
        {
            continue;
        }
        if let Some(ext) = p
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            && allowed.contains(&ext.as_str())
            && out.insert(ext, p).is_some()
        {
            return Err(fail("Ambiguous case-insensitive source family member"));
        }
    }
    if !out.contains_key(format.extension()) {
        return Err(fail("Selected source family header is missing"));
    }
    if matches!(format, Format::Scid3 | Format::Scid4) && out.len() != 3 {
        return Err(fail("Missing SCID family companion"));
    }
    Ok(out)
}

fn copy_family(
    source: &Path,
    format: Format,
    temp: &Path,
    cancel: &Cancel,
) -> Result<(PathBuf, u64)> {
    let source = source.canonicalize()?;
    let fixture = temp.join(format!("source.{}", format.extension()));
    let mut total = 0u64;
    let mut buf = vec![0u8; 1024 * 1024];
    for (ext, member) in family_members(&source, format)? {
        cancel.check()?;
        let m = member.symlink_metadata()?;
        if !m.file_type().is_file() {
            return Err(fail(
                "External benchmark source companion must be a regular file",
            ));
        }
        let expected = m.len();
        if total.checked_add(expected).is_none_or(|n| n > MAX_COPY) {
            return Err(fail("External reference source-copy limit: 1 GiB"));
        }
        let mut input = BufReader::new(File::open(&member)?);
        let mut writer = BufWriter::new(File::create_new(fixture.with_extension(ext))?);
        let mut copied = 0u64;
        loop {
            cancel.check()?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            copied = copied
                .checked_add(n as u64)
                .ok_or_else(|| fail("Source copy overflow"))?;
            total = total
                .checked_add(n as u64)
                .ok_or_else(|| fail("Source copy overflow"))?;
            if copied > expected || total > MAX_COPY {
                return Err(fail("Source changed or exceeded copy bound"));
            }
            writer.write_all(&buf[..n])?;
        }
        writer.flush()?;
        if copied != expected || member.metadata()?.len() != expected {
            return Err(fail("Source changed during copy"));
        }
    }
    Ok((fixture, total))
}

// Direct child ownership: all error, timeout, cancellation and unwind paths
// kill and reap an uncompleted child. Only documented trusted executables
// are supported; this is not a security sandbox for arbitrary programs.
struct RunningChild {
    child: Child,
    reaped: bool,
}
impl Drop for RunningChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
fn output_size(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => Ok(Some(m.len())),
        Ok(_) => Err(fail("Reference output is not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn run_external(
    backend: ReferenceBackend,
    exe: &Path,
    source: &Path,
    target: &Path,
    temp: &Path,
    start: Instant,
    cancel: &Cancel,
) -> Result<()> {
    let mut paths = vec![
        exe.parent()
            .ok_or_else(|| fail("Executable parent missing"))?
            .to_owned(),
    ];
    if let Some(old) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&old));
    }
    let path = std::env::join_paths(paths).map_err(|e| fail(e.to_string()))?;
    let mut cmd = Command::new(exe);
    match backend {
        ReferenceBackend::OfficialScid => {
            cmd.arg(source)
                .stdout(Stdio::from(File::create_new(target)?));
        }
        ReferenceBackend::PgnExtract => {
            cmd.arg("--quiet")
                .arg(source)
                .stdout(Stdio::from(File::create_new(target)?));
        }
        ReferenceBackend::Brett => {
            cmd.arg("export-pgn")
                .arg(source)
                .arg(target)
                .env("PLYBRIDGE_BRETT_CACHE", temp.join("brett-cache"))
                .stdout(Stdio::null());
        }
        ReferenceBackend::OsChessCbTool => {
            cmd.arg("pgn")
                .arg(source)
                .args(["--lang", "en", "--out"])
                .arg(target)
                .stdout(Stdio::null());
        }
    }
    // No unbounded stderr file. Exit, resource and logical mismatch errors
    // remain explicit. Tools must not be trusted solely because of a name.
    let mut child = RunningChild {
        child: cmd
            .current_dir(temp)
            .env("PATH", path)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
        reaped: false,
    };
    loop {
        if let Some(status) = child.child.try_wait()? {
            child.reaped = true;
            if !status.success() {
                return Err(fail(format!("Reference export exited {status}")));
            }
            break;
        }
        cancel.check()?;
        if start.elapsed() > Duration::from_secs(600)
            || output_size(target)?.is_some_and(|n| n > MAX_OUTPUT)
        {
            return Err(fail(
                "Reference export exceeded 10-minute or 2-GiB trial bound",
            ));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if output_size(target)?.is_none_or(|n| n > MAX_OUTPUT) {
        return Err(fail(
            "Missing reference output, or 2-GiB output bound exceeded",
        ));
    }
    OpenOptions::new().write(true).open(target)?.sync_all()?;
    Ok(())
}

/// Actual optional external conversion. The identical reference executable and
/// bounded disposable family are used; the native reference verifies the
/// original source, not merely the copy supplied to the child.
pub(crate) fn stage_cbtool_conversion(
    p: &crate::Plan,
    executable: &Path,
    staging: &Path,
    output: &Path,
    receipt: &mut crate::Receipt,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let backend = ReferenceBackend::OsChessCbTool;
    let exe = executable.canonicalize()?;
    if !exe.is_file() {
        return Err(fail("Select a trusted installed CBTool executable"));
    }
    let executable_sha256 = sha_file(&exe, cancel)?;
    let format = p.source_driver.format;
    let (fixture, source_family_bytes) = copy_family(&p.source, format, staging, cancel)?;
    receipt.external_execution = Some(crate::ExternalExecution {
        driver: "oschess-cbtool".into(),
        executable_sha256,
        configuration: backend.configuration(),
        source_family_bytes,
    });
    progress(Progress {
        phase: Phase::Writing,
        total_records: None,
        records: 0,
    });
    run_external(
        backend,
        &exe,
        &fixture,
        output,
        staging,
        Instant::now(),
        cancel,
    )?;
    progress(Progress {
        phase: Phase::Verifying,
        total_records: None,
        records: 0,
    });
    let original = verify(&p.source, format, output, Format::Pgn, p.policy, cancel)?;
    receipt.written_records = original.destination_records;
    receipt.source_coverage = original.source_coverage.clone();
    receipt.losses = original.permitted_losses.clone();
    receipt.verification = Some(original.clone());
    if !original.equal {
        return Err(fail(
            "External CBTool output differs from the exact admitted native projection; no output published",
        ));
    }
    // The child may have updated its disposable copy. It cannot change the
    // reference by doing so; compare original source against actual output.
    receipt.warnings.push(
        "Verified external PGN projection; not full native metadata/annotation equivalence.".into(),
    );
    Ok(())
}

struct BoundedOutput<W> {
    inner: W,
    bytes: u64,
}
impl<W: Write> Write for BoundedOutput<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self
            .bytes
            .checked_add(buf.len() as u64)
            .is_none_or(|n| n > MAX_OUTPUT)
        {
            return Err(std::io::Error::other("2-GiB output bound exceeded"));
        }
        let n = self.inner.write(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

pub fn benchmark_scid_export(
    source: &Path,
    format: Format,
    executable: &Path,
    runs: usize,
    cancel: &Cancel,
    progress: impl FnMut(Progress),
) -> Result<BenchmarkReport> {
    benchmark_export(
        source,
        format,
        ReferenceBackend::OfficialScid,
        executable,
        runs,
        cancel,
        progress,
    )
}

pub fn benchmark_export(
    source: &Path,
    format: Format,
    backend: ReferenceBackend,
    executable: &Path,
    runs: usize,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<BenchmarkReport> {
    if !backend.supports(format) || !(1..=9).contains(&runs) {
        return Err(fail(
            "Reference backend unavailable for format or invalid trial count",
        ));
    }
    let exe = executable.canonicalize()?;
    if !exe.is_file() {
        return Err(fail("Select the trusted installed reference executable"));
    }
    let executable_sha = sha_file(&exe, cancel)?;
    let companion_sha = if backend == ReferenceBackend::OfficialScid {
        let p = exe.with_file_name(if cfg!(windows) {
            "tkscid.exe"
        } else {
            "tkscid"
        });
        if p.is_file() {
            Some(sha_file(&p, cancel)?)
        } else {
            None
        }
    } else {
        None
    };
    let temp = tempfile::Builder::new()
        .prefix("plybridge-reference-")
        .tempdir()?;
    let (fixture, bytes) = copy_family(source, format, temp.path(), cancel)?;
    let policy = if format.native_source() {
        Policy::NativeProjection
    } else {
        Policy::Strict
    };
    // Establish expected logical projection and every loss count untimed.
    let mut logical = Logical::new();
    let mut coverage = SourceCoverage::default();
    let mut loss = Losses::default();
    visit_accounted(&fixture, format, cancel, &mut coverage, |mut r| {
        project(&mut r, Format::Pgn, policy, &mut loss, logical.count + 1)?;
        logical.add(&r)
    })?;
    let (records, digest) = logical.finish();
    let unavailable = if backend == ReferenceBackend::Brett && format == Format::ChessBase2 {
        // Exact upstream TwoCbhFile::open contract, on already independently
        // validated source family. Do not label a known unsupported revision
        // as a failed correctness result or rank it.
        let mut header = [0u8; 12];
        File::open(&fixture)?.read_exact(&mut header)?;
        if header[8] != 0x26 {
            Some(format!(
                "Brett supports 2CBH generation 0x26 only; source generation 0x{:02x}",
                header[8]
            ))
        } else if source.with_extension("brettann").symlink_metadata().is_ok() {
            Some(
                "Nonstandard Brett annotation sidecar excluded from the portable native comparison"
                    .into(),
            )
        } else if coverage.annotation_items != 0
            || coverage.omitted_annotation_items != 0
            || coverage.unresolved_attachments != 0
        {
            Some(
                "Brett does not decode standard 2CBA annotation items; source has annotations"
                    .into(),
            )
        } else {
            None
        }
    } else {
        None
    };
    let mut lanes = vec![
        BenchmarkLane {
            driver: format!("{} → PgnVault PGN", format.driver().id),
            status: BenchmarkStatus::Valid,
            reason: None,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        },
        BenchmarkLane {
            driver: format!("{} (caller-selected)", backend.label()),
            status: if unavailable.is_some() {
                BenchmarkStatus::Unavailable
            } else {
                BenchmarkStatus::Valid
            },
            reason: unavailable,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        },
    ];
    for n in 0..=runs {
        for j in 0..2 {
            let i = if n % 2 == 0 { j } else { 1 - j };
            if lanes[i].status != BenchmarkStatus::Valid {
                continue;
            }
            cancel.check()?;
            let target = temp.path().join(format!("lane-{i}-{n}.pgn"));
            let result = (|| -> Result<BenchmarkTrial> {
                let t = Instant::now();
                if i == 0 {
                    let mut out = BoundedOutput {
                        inner: BufWriter::new(File::create_new(&target)?),
                        bytes: 0,
                    };
                    let mut c = SourceCoverage::default();
                    let mut losses = Losses::default();
                    let mut ordinal = 0u64;
                    visit_accounted(&fixture, format, cancel, &mut c, |mut r| {
                        ordinal += 1;
                        project(&mut r, Format::Pgn, policy, &mut losses, ordinal)?;
                        plybyte::pgn::write_pgn(&r.game, &mut out, cancel)?;
                        if ordinal.is_multiple_of(4096) {
                            progress(Progress {
                                phase: Phase::Writing,
                                total_records: None,
                                records: ordinal,
                            });
                        }
                        Ok(())
                    })?;
                    out.flush()?;
                    out.inner.get_ref().sync_all()?;
                    if c != coverage || losses != loss {
                        return Err(NativeError::Corrupt(
                            "Source scope changed during export".into(),
                        )
                        .into());
                    }
                } else {
                    run_external(backend, &exe, &fixture, &target, temp.path(), t, cancel)?;
                }
                let elapsed = t.elapsed().as_secs_f64();
                let output_bytes = output_size(&target)?.ok_or_else(|| fail("Missing output"))?;
                if output_bytes > MAX_OUTPUT {
                    return Err(fail("Output trial exceeded 2 GiB"));
                }
                let v = verify(&fixture, format, &target, Format::Pgn, policy, cancel)?;
                if !v.equal
                    || v.source_digest != digest
                    || v.source_records != records
                    || v.source_coverage != coverage
                    || v.permitted_losses != loss
                {
                    return Err(fail(format!(
                        "Logical output mismatch: expected {records} records, got {}; digest equality {}; exact projection required (no speed rank)",
                        v.destination_records, v.equal
                    )));
                }
                Ok(BenchmarkTrial {
                    elapsed_seconds: elapsed,
                    records,
                    digest: digest.clone(),
                    source_coverage: coverage.clone(),
                    output_bytes: Some(output_bytes),
                })
            })();
            match result {
                Ok(t) => {
                    if n != 0 {
                        lanes[i].trials.push(t);
                    }
                }
                Err(e) if e.cancelled => return Err(e),
                Err(e) => {
                    lanes[i].status = BenchmarkStatus::Invalid;
                    lanes[i].reason = Some(e.to_string());
                }
            }
            let _ = fs::remove_file(target); // owned temporary output only
        }
    }
    for lane in &mut lanes {
        if lane.status != BenchmarkStatus::Valid {
            continue;
        }
        // A fully equal PGN projection is not a claim of complete native
        // source fidelity; known intended loss and actual wrong output differ.
        if coverage.requires_projection_consent() || loss.fields != 0 {
            lane.status = BenchmarkStatus::Scoped;
            lane.reason = Some(format!(
                "Verified equal representable PGN projection; {} native fields projected in {} records. Source coverage reported; not complete native fidelity.",
                loss.fields, loss.records
            ));
        }
        let mut values = lane
            .trials
            .iter()
            .map(|t| t.elapsed_seconds)
            .collect::<Vec<_>>();
        values.sort_by(f64::total_cmp);
        let mid = values.len() / 2;
        let med = if values.len().is_multiple_of(2) {
            (values[mid - 1] + values[mid]) / 2.
        } else {
            values[mid]
        };
        lane.median_seconds = Some(med);
        lane.records_per_second = Some(records as f64 / med.max(f64::EPSILON));
    }
    Ok(BenchmarkReport{
        schema_version:2,format,operation:format!("{} → verified PGN export (timed export only; validation outside both lanes)",format.extension().to_uppercase()),
        selected_file_bytes:bytes,source_scope:"Disposable supported source family copy, <=1 GiB; no original source paths passed. Exact PGN logical projection, coverage and known losses verified. Trusted external tool, not sandboxed; 10-minute timeout, 2-GiB polled output stop; stderr discarded.".into(),
        warmups:1,order:"One warmup each, alternating forward/reverse, warm filesystem cache; subprocess startup and 1-ms cancellation polling included (scheduler jitter possible)".into(),
        peak_process_rss_kib:process_peak(),memory_scope:"Parent high-water RSS on Linux; external child RSS unavailable, not a memory ranking".into(),
        digest_schema:"plybridge-logical-v2-sha256".into(),reference_executable_sha256:Some(executable_sha),reference_companion_sha256:companion_sha,reference_configuration:Some(backend.configuration()),
        permitted_projection_losses:Some(loss),reference_digest:digest,reference_records:records,reference_coverage:coverage,lanes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_output_bound_is_exact() {
        let mut out = BoundedOutput {
            inner: Vec::new(),
            bytes: MAX_OUTPUT - 2,
        };
        assert!(out.write_all(b"abc").is_err());
        assert!(out.inner.is_empty());
        out.write_all(b"ab").unwrap();
        assert_eq!(out.bytes, MAX_OUTPUT);
        assert!(out.write_all(b"c").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_external_child_is_reaped() {
        use std::os::unix::fs::PermissionsExt;
        let td = tempfile::tempdir().unwrap();
        let script = td.path().join("reference");
        fs::write(
            &script,
            b"#!/bin/sh\nprintf '%s' $$ > child.pid\nexec sleep 30\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let source = td.path().join("input.si4");
        let target = td.path().join("output.pgn");
        let dir = td.path().to_owned();
        let cancel = Cancel::default();
        let c = cancel.clone();
        let worker = std::thread::spawn(move || {
            run_external(
                ReferenceBackend::OfficialScid,
                &script,
                &source,
                &target,
                &dir,
                Instant::now(),
                &c,
            )
        });
        let start = Instant::now();
        let marker = td.path().join("child.pid");
        while !marker.is_file() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.cancel();
        let error = worker.join().unwrap().unwrap_err();
        assert!(error.cancelled, "{error:?}");
        let pid = fs::read_to_string(marker).unwrap();
        let still_running = Command::new("kill")
            .args(["-0", pid.trim()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(
            !still_running,
            "external direct child survived cancellation"
        );
    }
}
