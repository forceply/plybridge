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
        ("scidvault-si4-export",if crate::si4_output::available() {"native"} else {"unavailable"},"Fresh staged SI4 folder; strict portable facts, explicit counted native projection, atomic no-replace publication on supported filesystems"),
        ("official-scid","optional","Optional external GPL Scid PGN export comparison; user-selected trusted scidpgn; SI3/SI4 only, verified output"),
        ("official-scid-write","optional","Optional independently installed trusted tkscid, fresh SI4 strict PGN verified end-to-end write comparison; disposable outputs"),
        ("pgn-extract","optional","Optional external GPL-3 PGN re-export; strict logical equality required; unsupported comment placement mismatches are not ranked"),
        ("oschess-cb-bridge","optional","Optional independently installed AGPL CBH/2CBH PGN export; actual verified conversion or reference benchmark with matching projected output; no CBH writer"),
        ("brett-chess","optional","Isolated MIT 0.3.5 driver; classic CBH/SI3/SI4/PGN export reference, 2CBH generation 0x26 and no annotation sidecar; actual admitted projected output must match"),
        ("brett-write",if crate::si4_output::available() {"optional"} else {"unavailable"},"Strict authored PGN to fresh classic CBH, 0x26 2CBH without annotations, or SI4; independently verified complete family, no source loss or overwrite"),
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
    pub reference_companion_sha256: Option<String>,
    pub reference_configuration: Option<String>,
    pub permitted_projection_losses: Option<crate::Losses>,
    pub reference_digest: String,
    pub reference_records: u64,
    pub reference_coverage: SourceCoverage,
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
                total_records: None,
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
pub(crate) fn process_peak() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        s.lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|l| l.split_whitespace().next())
            .and_then(|l| l.parse().ok())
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
    Ok(BenchmarkReport{schema_version:2,format,operation:"full logical read + SHA256 verification".into(),selected_file_bytes:path.metadata()?.len(),source_scope:"Selected file size (companion families may contain additional files); source coverage included in every trial.".into(),warmups:1,order:"Untimed native admission, one warmup each, alternating forward/reverse lane order, warm filesystem cache; no cold-cache claim".into(),peak_process_rss_kib:process_peak(),memory_scope:"Process-wide high-water RSS on Linux only, not isolated per driver".into(),digest_schema:"plybridge-logical-v2-sha256".into(),reference_executable_sha256:None,reference_companion_sha256:None,reference_configuration:None,permitted_projection_losses:None,reference_digest:reference.digest,reference_records:reference.records,reference_coverage:reference.source_coverage,lanes})
}
