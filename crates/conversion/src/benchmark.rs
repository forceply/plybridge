//! Built-in equal-work, read-only logical traversal benchmark. Timings are
//! admitted only after every trial reproduces the verified reference digest.
use crate::{
    Cancel, Format, Logical, NativeResult, Phase, PlayableRecord, Progress, RecordAttributes,
    Result, SourceCoverage, fail, native, visit_accounted,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
    time::Instant,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DriverAdmission {
    pub id: String,
    pub status: String,
    pub scope: String,
}
pub fn driver_registry() -> Vec<DriverAdmission> {
    [
        ("pgnvault-plybyte-interchange","native","PGN strict bounded streaming import/export; PgnVault 0.4.1 semantic core"),
        ("pgnvault-direct","comparison","PGN direct streaming comparison on the same admitted source; no external competitor claim"),
        ("plybyte-native","native","PlyByte 0.4.0 .pbyte read and new-file write"),
        ("cbvault-native","native","CBH/2CBH read; bounded unencrypted single-family CBV/CBZ; representational coverage receipt"),
        ("scidvault-native","native","SI3/SI4/SI5 read; UTF-8 legacy text contract"),
        ("scidvault-si4-export","not integrated","Upstream fresh SI4 staged writer; separate multi-file destination admission"),
        ("official-scid","optional","Optional external GPL Scid PGN export comparison; user-selected trusted scidpgn; SI3/SI4 only, verified output"),
        ("oschess-cb-bridge","unavailable","Optional external CBH/2CBH read reference; current public reader, not accepted writer"),
        ("brett-chess","unavailable","MIT classic/2CBH/SCID writer candidate; known 2CBA annotation limitations; no admitted command contract"),
    ].into_iter().map(|(id,status,scope)|DriverAdmission{id:id.into(),status:status.into(),scope:scope.into()}).collect()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkStatus {
    Valid,
    Scoped,
    Invalid,
    Unavailable,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkTrial {
    pub elapsed_seconds: f64,
    pub records: u64,
    pub digest: String,
    pub source_coverage: SourceCoverage,
    pub output_bytes: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkLane {
    pub driver: String,
    pub status: BenchmarkStatus,
    pub reason: Option<String>,
    pub trials: Vec<BenchmarkTrial>,
    pub median_seconds: Option<f64>,
    pub records_per_second: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub schema_version: u32,
    pub format: Format,
    pub operation: String,
    pub selected_file_bytes: u64,
    pub source_scope: String,
    pub warmups: usize,
    pub order: String,
    pub peak_process_rss_kib: Option<u64>,
    pub memory_scope: String,
    pub digest_schema: String,
    pub reference_executable_sha256: Option<String>,
    pub reference_digest: String,
    pub reference_records: u64,
    pub lanes: Vec<BenchmarkLane>,
}
fn direct_pgn(
    path: &Path,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    mut f: impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    use pgnvault::driver::interchange::{PgnInterchangeConfig, read_pgn_games};
    let mut config = PgnInterchangeConfig::strict_canonical_interchange();
    let b = &mut config.parse_options.budget;
    b.max_tag_name_bytes = 1 << 20;
    b.max_tag_value_bytes = 1 << 20;
    b.max_comment_bytes = 1 << 20;
    b.max_rav_depth = 128;
    b.max_tags_per_record = 32 << 20;
    b.max_moves_per_record = 32 << 20;
    b.max_working_memory_bytes = 32 << 20;
    b.stream_buffer_capacity = (1 << 20) + 4;
    struct CancelReader<'a, R> {
        reader: R,
        cancel: &'a Cancel,
    }
    impl<R: Read> Read for CancelReader<'_, R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.cancel.check().is_err() {
                return Err(std::io::Error::other("cancelled"));
            }
            self.reader.read(buf)
        }
    }
    let input = CancelReader {
        reader: BufReader::new(File::open(path).map_err(native)?),
        cancel,
    };
    read_pgn_games(input, &config, cancel, |game| {
        let attributes = RecordAttributes::authored(&game)?;
        let r = PlayableRecord { game, attributes };
        coverage.playable(&r);
        f(r)
    })?;
    Ok(())
}
fn trial(
    path: &Path,
    format: Format,
    direct: bool,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<BenchmarkTrial> {
    let t = Instant::now();
    let mut l = Logical::new();
    let mut coverage = SourceCoverage::default();
    let mut add = |r| {
        l.add(&r)?;
        if l.count.is_multiple_of(4096) {
            progress(Progress {
                phase: Phase::Verifying,
                records: l.count,
            });
        }
        Ok(())
    };
    if direct {
        direct_pgn(path, cancel, &mut coverage, &mut add)?;
    } else {
        visit_accounted(path, format, cancel, &mut coverage, &mut add)?;
    }
    let (records, digest) = l.finish();
    Ok(BenchmarkTrial {
        elapsed_seconds: t.elapsed().as_secs_f64(),
        records,
        digest,
        source_coverage: coverage,
        output_bytes: None,
    })
}
fn matches_reference(a: &BenchmarkTrial, b: &BenchmarkTrial) -> bool {
    a.records == b.records && a.digest == b.digest && a.source_coverage == b.source_coverage
}
fn process_peak() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        return s
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|l| l.split_whitespace().next())
            .and_then(|l| l.parse().ok());
    }
    #[cfg(not(target_os = "linux"))]
    None
}
pub fn benchmark_read(
    path: &Path,
    format: Format,
    runs: usize,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<BenchmarkReport> {
    if !(1..=9).contains(&runs) {
        return Err(fail("Benchmark trials must be 1..9"));
    }
    // Untimed admission/reference. It establishes both the strict wrapper's
    // raw-record bounds and exact logical facts for subsequent matched lanes.
    let reference = trial(path, format, false, cancel, &mut progress)?;
    let mut lanes = vec![BenchmarkLane {
        driver: format.driver().id,
        status: BenchmarkStatus::Valid,
        reason: None,
        trials: vec![],
        median_seconds: None,
        records_per_second: None,
    }];
    if format == Format::Pgn {
        lanes.push(BenchmarkLane {
            driver: "pgnvault-direct".into(),
            status: BenchmarkStatus::Valid,
            reason: None,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        });
    }
    // One warm-up per lane; alternate AB/BA rather than running one driver in
    // a permanently colder position. Do not flush OS caches or force GC.
    for run in 0..=runs {
        for j in 0..lanes.len() {
            let i = if run % 2 == 0 { j } else { lanes.len() - 1 - j };
            if lanes[i].status == BenchmarkStatus::Invalid {
                continue;
            }
            cancel.check()?;
            match trial(path, format, i == 1, cancel, &mut progress) {
                Ok(t) if matches_reference(&t, &reference) => {
                    if run != 0 {
                        lanes[i].trials.push(t);
                    }
                }
                Ok(t) => {
                    lanes[i].status = BenchmarkStatus::Invalid;
                    lanes[i].reason = Some(format!(
                        "Logical digest/count/coverage mismatch: {} records",
                        t.records
                    ));
                    lanes[i].trials.push(t);
                }
                Err(e) if e.cancelled => return Err(e),
                Err(e) => {
                    lanes[i].status = BenchmarkStatus::Invalid;
                    lanes[i].reason = Some(e.to_string());
                }
            }
        }
    }
    for lane in &mut lanes {
        if lane.status != BenchmarkStatus::Valid {
            continue;
        }
        if reference.source_coverage.requires_projection_consent() {
            lane.status = BenchmarkStatus::Scoped;
            lane.reason=Some("Playable projection only: source coverage has exclusions or unrepresented facts. Not ranked as complete-source equivalence.".into());
        }
        let mut times = lane
            .trials
            .iter()
            .map(|t| t.elapsed_seconds)
            .collect::<Vec<_>>();
        times.sort_by(f64::total_cmp);
        let mid = times.len() / 2;
        let med = if times.len().is_multiple_of(2) {
            (times[mid - 1] + times[mid]) / 2.
        } else {
            times[mid]
        };
        lane.median_seconds = Some(med);
        lane.records_per_second = Some(reference.records as f64 / med.max(f64::EPSILON));
    }
    if format != Format::Pgn {
        lanes.push(BenchmarkLane {
            driver: match format {
                Format::Scid3 | Format::Scid4 | Format::Scid5 => "official-scid",
                Format::ChessBase | Format::ChessBase2 | Format::ChessBaseArchive => {
                    "oschess-cb-bridge"
                }
                _ => "independent-plybyte-reference",
            }
            .into(),
            status: BenchmarkStatus::Unavailable,
            reason: Some(if matches!(format,Format::Scid3|Format::Scid4) {"No installed same-contract raw-read adapter. Use the separate verified PGN export comparison."} else {"No independently qualified same-contract adapter installed for this format."}.into()),
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        });
    }
    Ok(BenchmarkReport{schema_version:1,format,operation:"full logical read + SHA256 verification".into(),selected_file_bytes:path.metadata()?.len(),source_scope:"Selected file size (companion families may contain additional files); source coverage included in every trial.".into(),warmups:1,order:"Untimed native admission, one warmup each, alternating forward/reverse lane order, warm filesystem cache; no cold-cache claim".into(),peak_process_rss_kib:process_peak(),memory_scope:"Process-wide high-water RSS on Linux only, not isolated per driver".into(),digest_schema:"plybridge-logical-v2-sha256".into(),reference_executable_sha256:None,reference_digest:reference.digest,reference_records:reference.records,lanes})
}

/// A distinct export workload, with a qualified, caller-selected official
/// Scid scidpgn executable. No bundled GPL-2-only code or implicit downloads.
/// Both lanes export the same disposable SCID source to new PGN files, then
/// independently reopen and compare exactly the authorized logical projection.
/// The staged source copy and verification are outside both measured intervals.
pub fn benchmark_scid_export(
    source: &Path,
    format: Format,
    executable: &Path,
    runs: usize,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<BenchmarkReport> {
    use crate::{Losses, Policy, project, verify};
    use std::{
        fs,
        io::{BufWriter, Write},
        process::{Command, Stdio},
        time::Duration,
    };
    if !matches!(format, Format::Scid3 | Format::Scid4) || !(1..=9).contains(&runs) {
        return Err(fail("Reference SCID export supports SI3/SI4, 1..9 trials"));
    }
    let exe = executable.canonicalize()?;
    if !exe.is_file() {
        return Err(fail("Select a trusted installed scidpgn executable"));
    }
    let source = source.canonicalize()?;
    let suffix = if format == Format::Scid3 { "3" } else { "4" };
    let temp = tempfile::Builder::new()
        .prefix("plybridge-reference-")
        .tempdir()?;
    let fixture = temp.path().join(format!("source.si{suffix}"));
    let mut bytes = 0u64;
    // Deliberately bounded external benchmark staging; original native
    // benchmark remains available without a duplicate database.
    for ext in [
        format!("si{suffix}"),
        format!("sn{suffix}"),
        format!("sg{suffix}"),
    ] {
        cancel.check()?;
        let member = source.with_extension(&ext);
        let len = member.metadata()?.len();
        bytes = bytes
            .checked_add(len)
            .ok_or_else(|| fail("SCID source size overflow"))?;
        if bytes > 1024 * 1024 * 1024 {
            return Err(fail(
                "External reference benchmark source-copy limit: 1 GiB",
            ));
        }
        let out = fixture.with_extension(ext);
        // Bounded copy, cancellation between 1 MiB reads.
        let mut input = BufReader::new(File::open(member)?);
        let mut writer = BufWriter::new(File::create_new(out)?);
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            cancel.check()?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
        writer.flush()?;
    }
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut exe_file = File::open(&exe)?;
    let mut buf = [0u8; 65536];
    loop {
        cancel.check()?;
        let n = exe_file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let executable_sha = format!("{:x}", hash.finalize());
    let mut logical = Logical::new();
    let mut coverage = SourceCoverage::default();
    let mut loss = Losses::default();
    visit_accounted(&fixture, format, cancel, &mut coverage, |mut r| {
        project(
            &mut r,
            Format::Pgn,
            Policy::NativeProjection,
            &mut loss,
            logical.count + 1,
        )?;
        logical.add(&r)
    })?;
    let (records, digest) = logical.finish();
    let mut lanes = vec![
        BenchmarkLane {
            driver: "scidvault-native → PgnVault PGN".into(),
            status: BenchmarkStatus::Valid,
            reason: None,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        },
        BenchmarkLane {
            driver: "external scidpgn (caller-selected)".into(),
            status: BenchmarkStatus::Valid,
            reason: None,
            trials: vec![],
            median_seconds: None,
            records_per_second: None,
        },
    ];
    for n in 0..=runs {
        for j in 0..2 {
            let i = if n % 2 == 0 { j } else { 1 - j };
            if lanes[i].status == BenchmarkStatus::Invalid {
                continue;
            }
            cancel.check()?;
            let target = temp.path().join(format!("lane-{i}-{n}.pgn"));
            let result = (|| -> Result<BenchmarkTrial> {
                let t = Instant::now();
                if i == 0 {
                    let mut out = BufWriter::new(File::create_new(&target)?);
                    let mut c = SourceCoverage::default();
                    let mut losses = Losses::default();
                    let mut ordinal = 0u64;
                    visit_accounted(&fixture, format, cancel, &mut c, |mut r| {
                        ordinal += 1;
                        project(
                            &mut r,
                            Format::Pgn,
                            Policy::NativeProjection,
                            &mut losses,
                            ordinal,
                        )?;
                        plybyte::pgn::write_pgn(&r.game, &mut out, cancel)?;
                        if ordinal.is_multiple_of(4096) {
                            if out.get_ref().metadata().map_err(native)?.len()
                                > 2 * 1024 * 1024 * 1024
                            {
                                return Err(crate::NativeError::ResourceLimit);
                            }
                            progress(Progress {
                                phase: Phase::Writing,
                                records: ordinal,
                            });
                        }
                        Ok(())
                    })?;
                    out.flush()?;
                    out.get_ref().sync_all()?;
                } else {
                    let stdout = File::create_new(&target)?;
                    let stderr = File::create_new(temp.path().join(format!("lane-{i}-{n}.log")))?;
                    let mut paths = vec![
                        exe.parent()
                            .ok_or_else(|| fail("Executable parent missing"))?
                            .to_owned(),
                    ];
                    if let Some(old) = std::env::var_os("PATH") {
                        paths.extend(std::env::split_paths(&old));
                    }
                    let path = std::env::join_paths(paths).map_err(|e| fail(e.to_string()))?;
                    let mut child = Command::new(&exe)
                        .arg(&fixture)
                        .current_dir(temp.path())
                        .env("PATH", path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::from(stdout))
                        .stderr(Stdio::from(stderr))
                        .spawn()?;
                    loop {
                        if let Some(status) = child.try_wait()? {
                            if !status.success() {
                                return Err(fail(format!("Reference export exited {status}")));
                            }
                            break;
                        }
                        if cancel.check().is_err()
                            || t.elapsed() > Duration::from_secs(600)
                            || target.metadata()?.len() > 2 * 1024 * 1024 * 1024
                        {
                            let _ = child.kill();
                            let _ = child.wait();
                            cancel.check()?;
                            return Err(fail(
                                "Reference export exceeded 10-minute or 2-GiB output trial bound",
                            ));
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(&target)?
                        .sync_all()?;
                }
                let elapsed = t.elapsed().as_secs_f64();
                let output_bytes = target.metadata()?.len();
                if output_bytes > 2 * 1024 * 1024 * 1024 {
                    return Err(fail("Reference export exceeded 2-GiB output trial bound"));
                }
                let v = verify(
                    &fixture,
                    format,
                    &target,
                    Format::Pgn,
                    Policy::NativeProjection,
                    cancel,
                )?;
                if !v.equal
                    || v.source_digest != digest
                    || v.source_records != records
                    || v.source_coverage != coverage
                {
                    return Err(fail(format!(
                        "Reference/output mismatch: expected {records} records, got {}; exact logical digest equality {}",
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
                Ok(trial) => {
                    if n != 0 {
                        lanes[i].trials.push(trial);
                    }
                }
                Err(e) if e.cancelled => return Err(e),
                Err(e) => {
                    lanes[i].status = BenchmarkStatus::Invalid;
                    lanes[i].reason = Some(e.to_string());
                }
            }
            let _ = fs::remove_file(target); // owned benchmark-only output
        }
    }
    for lane in &mut lanes {
        if lane.status != BenchmarkStatus::Valid {
            continue;
        }
        // Explicit PGN projection is the comparison contract, not a claim of
        // proprietary metadata fidelity. A native source with skipped slots
        // is not ranked as full-source equivalent.
        if coverage.requires_projection_consent() {
            lane.status = BenchmarkStatus::Scoped;
            lane.reason = Some(
                "Verified authorized playable PGN projection, not full native source fidelity"
                    .into(),
            );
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
    Ok(BenchmarkReport{schema_version:1,format,operation:"SCID → verified PGN export (timed export only; validation outside both lanes)".into(),selected_file_bytes:bytes,source_scope:"Complete disposable SI3/SI4 source family copy, <=1 GiB; no original source changes. Explicit PGN projection verified record-by-record digest.".into(),warmups:1,order:"One warmup each, alternating forward/reverse, warm filesystem cache, no cold-cache claim; subprocess startup and cancellation polling included (1 ms interval; scheduler jitter possible)".into(),peak_process_rss_kib:process_peak(),memory_scope:"Parent high-water RSS on Linux only; external child RSS unavailable, not a memory ranking".into(),digest_schema:"plybridge-logical-v2-sha256".into(),reference_executable_sha256:Some(executable_sha),reference_digest:digest,reference_records:records,lanes})
}
