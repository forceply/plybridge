//! Same-corpus format workbench. A lane is admitted only after exact strict
//! canonical readback. All comparison artifacts live in one guarded,
//! disposable workspace; no original database or source sidecar is created.
use crate::{
    BenchmarkStatus, Cancel, Failure, Format, Logical, Losses, NativeError, Outcome, Phase, Policy,
    Progress, QueryBenchCase, QueryBenchmarkConfig, QueryBenchmarkReport, Result, SourceCoverage,
    Verification, brett_write, execute, execute_brett_write, fail,
    format_suite_stage::{SelectedPrefix, SuiteStage, select_prefix, verify_original},
    plan, plan_brett_write,
    query_benchmark::benchmark_queries_in,
    si4_output, validate_coverage, visit_accounted,
};
use chessdb::{
    record::Line,
    text::{Needle, TextMatch},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_RECORDS: u64 = 10_000_000;
const MAX_SCRATCH: u64 = 64 << 30;
const MAX_SOURCE_BYTES: u64 = 128 << 30;
const OPERATIONS: [&str; 6] = [
    "Player (either colour, folded exact name)",
    "Year at or after given year",
    "Exact position (mainline)",
    "Queenless material (both sides, mainline)",
    "Player AND exact position",
    "Opening explorer (first mainline occurrence)",
];

#[derive(Clone, Debug)]
pub struct FormatSuiteConfig {
    pub record_limit: u64,
    pub runs: usize,
    pub scratch_parent: PathBuf,
    pub scratch_budget_bytes: u64,
    pub formats: Vec<Format>,
    pub brett_helper: Option<PathBuf>,
    pub query: QueryBenchmarkConfig,
}
impl Default for FormatSuiteConfig {
    fn default() -> Self {
        Self {
            record_limit: 100_000,
            runs: 3,
            scratch_parent: std::env::temp_dir(),
            scratch_budget_bytes: 2 << 30,
            formats: vec![Format::Pgn, Format::PlyByte, Format::Scid4],
            brett_helper: None,
            query: QueryBenchmarkConfig::default(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FormatSuiteQueryCase {
    pub operation: String,
    pub status: BenchmarkStatus,
    pub reason: Option<String>,
    pub membership_sha256: Option<String>,
    pub explorer_sha256: Option<String>,
    pub median_count_or_statistics_seconds: Option<f64>,
    pub median_first_page_seconds: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FormatSuiteLane {
    pub format: Format,
    pub driver: String,
    pub build_driver: String,
    pub builder_executable_sha256: Option<String>,
    pub status: BenchmarkStatus,
    pub reason: Option<String>,
    /// Complete persistent family bytes after the handle closes. For PGN
    /// this excludes the separately reported disposable query index.
    pub storage_bytes: Option<u64>,
    pub storage_auxiliary_bytes: Option<u64>,
    pub build_seconds: Option<f64>,
    pub logical_sha256: Option<String>,
    pub target_coverage: Option<SourceCoverage>,
    pub target_normalizations: Option<Losses>,
    pub read_trials_seconds: Vec<f64>,
    pub read_median_seconds: Option<f64>,
    pub read_records_per_second: Option<f64>,
    pub read_status: BenchmarkStatus,
    pub read_reason: Option<String>,
    /// Original independently verified per-format query evidence, including
    /// any incompatible result contract and preparation/index costs.
    pub query_report: Option<QueryBenchmarkReport>,
    pub query_cases: Vec<FormatSuiteQueryCase>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FormatSuiteReport {
    pub schema_version: u32,
    pub requested_records: u64,
    pub selected_records: u64,
    pub source_exhausted: bool,
    pub source_bytes: u64,
    pub source_sha256: String,
    pub canonical_bytes: u64,
    /// SHA256 over exact canonical logical ordered selected records, not
    /// over PGN text bytes.
    pub canonical_sha256: String,
    pub canonical_digest_schema: String,
    pub canonicalization_seconds: f64,
    pub source_unchanged: bool,
    pub scratch_budget_bytes: u64,
    pub scratch_reserve_bytes: u64,
    pub scratch_cleaned: bool,
    pub scratch_cleanup_warning: Option<String>,
    pub query_config: QueryBenchmarkConfig,
    pub methodology: String,
    pub lanes: Vec<FormatSuiteLane>,
}

struct Lane {
    report: FormatSuiteLane,
    /// For files this is the actual selected file; for SI4 / Brett formats
    /// it is the family folder. Query calls use the header inside that folder.
    destination: Option<PathBuf>,
    query_path: Option<PathBuf>,
}
fn accepted(status: BenchmarkStatus) -> bool {
    matches!(status, BenchmarkStatus::Valid | BenchmarkStatus::Scoped)
}
fn initial_lane(format: Format) -> Lane {
    let driver = format.driver();
    Lane {
        destination: None,
        query_path: None,
        report: FormatSuiteLane {
            format,
            driver: format!("{} {}", driver.id, driver.version),
            build_driver: match format {
                Format::Pgn => "Canonical PGN baseline (not a writer trial)".into(),
                Format::PlyByte => "PlyByte native COMPACT profile".into(),
                Format::Scid4 => "ScidVault native SI4 writer".into(),
                Format::ChessBase | Format::ChessBase2 => {
                    "Selected independent Brett format helper".into()
                }
                _ => "Unavailable".into(),
            },
            builder_executable_sha256: None,
            status: BenchmarkStatus::Unavailable,
            reason: None,
            storage_bytes: None,
            storage_auxiliary_bytes: None,
            build_seconds: None,
            logical_sha256: None,
            target_coverage: None,
            target_normalizations: None,
            read_trials_seconds: vec![],
            read_median_seconds: None,
            read_records_per_second: None,
            read_status: BenchmarkStatus::Unavailable,
            read_reason: None,
            query_report: None,
            query_cases: vec![],
        },
    }
}
fn verify_receipt(v: &Verification, prefix: &SelectedPrefix) -> bool {
    v.equal
        && v.source_records == prefix.records
        && v.destination_records == prefix.records
        && v.source_digest == prefix.logical_digest
        && v.destination_digest == prefix.logical_digest
        && v.permitted_losses.records == 0
        && v.permitted_losses.fields == 0
        && !v.source_coverage.requires_projection_consent()
}
fn invalidate_lane(lane: &mut Lane, status: BenchmarkStatus, reason: impl Into<String>) {
    let reason = reason.into();
    lane.report.status = status;
    lane.report.reason = Some(reason.clone());
    lane.report.read_status = status;
    lane.report.read_reason = Some(reason);
    lane.report.read_trials_seconds.clear();
    lane.report.read_median_seconds = None;
    lane.report.read_records_per_second = None;
}
fn fail_if_interrupted(stage: &SuiteStage, user: &Cancel) -> Result<()> {
    if let Some(reason) = stage.guard_error() {
        return Err(fail(format!("Format suite scratch guard: {reason}")));
    }
    user.check()?;
    stage.check()?;
    Ok(())
}
fn translate_failure(stage: &SuiteStage, user: &Cancel, failure: Failure) -> Failure {
    if let Some(reason) = stage.guard_error() {
        return fail(format!("Format suite scratch guard: {reason}"));
    }
    if user.check().is_err() {
        return Failure {
            message: "Format suite cancelled".into(),
            cancelled: true,
        };
    }
    failure
}
fn line_annotated(line: &Line) -> bool {
    !line.initial_comments.is_empty()
        || line.moves.iter().any(|n| {
            !n.annotation.before.is_empty()
                || !n.annotation.after.is_empty()
                || !n.annotation.nags.is_empty()
                || n.alternatives.iter().any(line_annotated)
        })
}
fn has_annotations(path: &Path, cancel: &Cancel) -> Result<bool> {
    let mut annotated = false;
    visit_accounted(
        path,
        Format::Pgn,
        cancel,
        &mut SourceCoverage::default(),
        |r| {
            annotated |= line_annotated(&r.game.line);
            Ok(())
        },
    )?;
    Ok(annotated)
}
/// Compute base family bytes. A fresh PlyByte read may create lock/ownership
/// sidecars; count every regular file in its exclusively owned lane parent
/// instead of silently ignoring them. No unrelated user files are included.
fn storage(lane: &Lane) -> Result<(u64, u64)> {
    let path = lane
        .destination
        .as_ref()
        .ok_or_else(|| fail("Missing admitted storage path"))?;
    match lane.report.format {
        Format::Pgn => Ok((regular_size(path)?, 0)),
        Format::PlyByte => {
            let base = regular_size(path)?;
            let mut auxiliary = 0u64;
            for entry in fs::read_dir(
                path.parent()
                    .ok_or_else(|| fail("Missing native lane folder"))?,
            )? {
                let entry = entry?;
                if entry.path() != *path {
                    auxiliary = auxiliary
                        .checked_add(regular_size(&entry.path())?)
                        .ok_or_else(|| fail("Storage size overflow"))?;
                }
            }
            Ok((
                base.checked_add(auxiliary)
                    .ok_or_else(|| fail("Storage size overflow"))?,
                auxiliary,
            ))
        }
        _ => {
            let mut bytes = 0u64;
            for entry in fs::read_dir(path)? {
                bytes = bytes
                    .checked_add(regular_size(&entry?.path())?)
                    .ok_or_else(|| fail("Storage size overflow"))?;
            }
            Ok((bytes, 0))
        }
    }
}
fn regular_size(path: &Path) -> Result<u64> {
    let m = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(fail("Reparse object in benchmark storage"));
        }
    }
    if !m.file_type().is_file() {
        return Err(fail("Non-regular object in benchmark storage"));
    }
    Ok(m.len())
}
struct BuildContext<'a> {
    stage: &'a SuiteStage,
    source: &'a Path,
    prefix: &'a SelectedPrefix,
    annotated: bool,
    helper: Option<&'a Path>,
    user: &'a Cancel,
}
fn build_lane(
    lane: &mut Lane,
    context: &BuildContext<'_>,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let BuildContext {
        stage,
        source,
        prefix,
        annotated,
        helper,
        user,
    } = *context;
    fail_if_interrupted(stage, user)?;
    let format = lane.report.format;
    if format == Format::Pgn {
        lane.destination = Some(source.into());
        lane.query_path = Some(source.into());
        lane.report.status = BenchmarkStatus::Valid;
        lane.report.logical_sha256 = Some(prefix.logical_digest.clone());
        // Canonicalization already measured separately; PGN is the baseline
        // source representation, not a fresh-format writer trial.
        lane.report.storage_bytes = Some(prefix.canonical_bytes);
        lane.report.storage_auxiliary_bytes = Some(0);
        return Ok(());
    }
    if matches!(format, Format::ChessBase | Format::ChessBase2) {
        if format == Format::ChessBase2 && annotated {
            invalidate_lane(
                lane,
                BenchmarkStatus::Unavailable,
                "Strict format suite currently admits unannotated PGN to Brett 0x26 2CBH only. This selected source contains comments or NAGs; no stripped subset or silent annotation projection was used.",
            );
            return Ok(());
        }
        if helper.is_none() {
            invalidate_lane(
                lane,
                BenchmarkStatus::Unavailable,
                "Select the trusted bundled Brett format helper to build this lane",
            );
            return Ok(());
        }
        if prefix.canonical_bytes > 1 << 30 {
            invalidate_lane(
                lane,
                BenchmarkStatus::Unavailable,
                "Brett strict writer input exceeds its existing 1 GiB PGN limit",
            );
            return Ok(());
        }
    }
    let parent = stage.root().join(format!("lane-{}", format.extension()));
    fs::create_dir(&parent)?;
    let (destination, query_path) = match format {
        Format::PlyByte => {
            let p = parent.join("games.pbyte");
            (p.clone(), p)
        }
        Format::Scid4 => {
            let p = parent.join("family.scid4");
            (p.clone(), p.join("database.si4"))
        }
        Format::ChessBase => {
            let p = parent.join("family.classic");
            (p.clone(), p.join("database.cbh"))
        }
        Format::ChessBase2 => {
            let p = parent.join("family.modern");
            (p.clone(), p.join("database.2cbh"))
        }
        _ => return Err(fail("Unsupported format suite writer")),
    };
    let started = Instant::now();
    let admitted = if matches!(format, Format::ChessBase | Format::ChessBase2) {
        let p = match plan_brett_write(
            source,
            &destination,
            format,
            helper.expect("admitted helper"),
        ) {
            Ok(p) => p,
            Err(e) => {
                fail_if_interrupted(stage, user)?;
                invalidate_lane(lane, BenchmarkStatus::Unavailable, e.message);
                return Ok(());
            }
        };
        let mut last_phase = None;
        let receipt = execute_brett_write(p, stage.cancel(), |update| {
            last_phase = Some(update.phase);
            progress(update);
        });
        lane.report.builder_executable_sha256 = receipt.executable_sha256.clone();
        fail_if_interrupted(stage, user)?;
        if receipt.outcome != Outcome::Completed {
            let reason = if receipt.errors.is_empty() {
                "Brett writer failed without a verification receipt".into()
            } else {
                receipt.errors.join("; ")
            };
            let phase = match last_phase {
                Some(Phase::Writing) => "writing",
                Some(Phase::Verifying) => "verifying",
                Some(Phase::Finalizing) => "finalizing",
                None => "admission / staged input preparation",
            };
            let verified = receipt
                .verification
                .as_ref()
                .is_some_and(|v| v.logical.equal);
            // Failed lanes remain invalid; this is diagnostic context only,
            // not an accepted readback or eligible timing.
            invalidate_lane(
                lane,
                BenchmarkStatus::Invalid,
                format!(
                    "Brett writer failed during {phase} (readback verified: {verified}; staging residue: {}): {reason}",
                    receipt.staging_residue.is_some()
                ),
            );
            return Ok(());
        }
        if let Some(v) = receipt.verification {
            lane.report.target_coverage = Some(v.target_coverage);
            lane.report.target_normalizations = Some(v.target_normalizations);
            verify_receipt(&v.logical, prefix)
        } else {
            false
        }
    } else {
        let p = match plan(source, Format::Pgn, &destination, format, Policy::Strict) {
            Ok(p) => p,
            Err(e) => {
                fail_if_interrupted(stage, user)?;
                invalidate_lane(lane, BenchmarkStatus::Unavailable, e.message);
                return Ok(());
            }
        };
        let receipt = execute(p, stage.cancel(), &mut *progress);
        fail_if_interrupted(stage, user)?;
        if receipt.outcome != Outcome::Completed {
            let reason = if receipt.errors.is_empty() {
                "Native writer failed without a verification receipt".into()
            } else {
                receipt.errors.join("; ")
            };
            invalidate_lane(lane, BenchmarkStatus::Invalid, reason);
            return Ok(());
        }
        receipt
            .verification
            .as_ref()
            .is_some_and(|v| verify_receipt(v, prefix))
    };
    if !admitted {
        invalidate_lane(
            lane,
            BenchmarkStatus::Invalid,
            "Writer readback did not prove the exact canonical source count/digest/zero-loss contract",
        );
        return Ok(());
    }
    lane.destination = Some(destination);
    lane.query_path = Some(query_path);
    lane.report.build_seconds = Some(started.elapsed().as_secs_f64());
    lane.report.logical_sha256 = Some(prefix.logical_digest.clone());
    lane.report.status = BenchmarkStatus::Valid;
    let (bytes, aux) = storage(lane)?;
    lane.report.storage_bytes = Some(bytes);
    lane.report.storage_auxiliary_bytes = Some(aux);
    Ok(())
}
fn strict_read(path: &Path, format: Format, cancel: &Cancel) -> Result<Logical> {
    match format {
        Format::Scid4 => si4_output::destination_digest(path, cancel, |_| {}),
        Format::ChessBase | Format::ChessBase2 => {
            brett_write::target_family_digest(path, format, cancel)
        }
        _ => {
            let mut digest = Logical::new();
            let mut coverage = SourceCoverage::default();
            visit_accounted(path, format, cancel, &mut coverage, |r| {
                if r.attributes.kind != chessdb::query::RecordKind::Game {
                    return Err(NativeError::Corrupt(
                        "Format-suite lane contains non-game record".into(),
                    ));
                }
                digest.add(&r)
            })?;
            validate_coverage(&coverage, Policy::Strict)?;
            if coverage.games != digest.count || coverage.slots != digest.count {
                return Err(fail(
                    "Format-suite lane coverage differs from exact game count",
                ));
            }
            Ok(digest)
        }
    }
}
fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.
    } else {
        sorted[mid]
    })
}
fn read_trials(
    lanes: &mut [Lane],
    stage: &SuiteStage,
    prefix: &SelectedPrefix,
    runs: usize,
    user: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let indexes: Vec<_> = lanes
        .iter()
        .enumerate()
        .filter_map(|(i, l)| accepted(l.report.status).then_some(i))
        .collect();
    if indexes.is_empty() {
        return Ok(());
    }
    for run in 0..=runs {
        for step in 0..indexes.len() {
            let lane = &mut lanes[indexes[(run + step) % indexes.len()]];
            if !accepted(lane.report.status) {
                continue;
            }
            fail_if_interrupted(stage, user)?;
            progress(Progress {
                phase: Phase::Verifying,
                total_records: None,
                records: 0,
            });
            let start = Instant::now();
            let read = strict_read(
                lane.destination.as_ref().expect("admitted lane"),
                lane.report.format,
                stage.cancel(),
            );
            let seconds = start.elapsed().as_secs_f64();
            fail_if_interrupted(stage, user)?;
            match read {
                Ok(digest) => {
                    let (count, hash) = digest.finish();
                    if count != prefix.records || hash != prefix.logical_digest {
                        invalidate_lane(
                            lane,
                            BenchmarkStatus::Invalid,
                            format!(
                                "Full read returned {count} records and digest {hash}, expected {} / {}",
                                prefix.records, prefix.logical_digest
                            ),
                        );
                    } else if run != 0 {
                        lane.report.read_trials_seconds.push(seconds);
                    }
                }
                Err(e) => invalidate_lane(lane, BenchmarkStatus::Invalid, e.message),
            }
        }
    }
    for lane in lanes {
        if accepted(lane.report.status) && lane.report.read_trials_seconds.len() == runs {
            lane.report.read_status = BenchmarkStatus::Valid;
            lane.report.read_median_seconds = median(&lane.report.read_trials_seconds);
            lane.report.read_records_per_second = lane
                .report
                .read_median_seconds
                .map(|s| prefix.records as f64 / s.max(f64::EPSILON));
            lane.report.read_reason=Some("Fresh handle, complete logical read and exact portable SHA256; rotating trial order, filesystem cache may be warm".into());
        }
    }
    Ok(())
}
fn query_config_matches(a: &QueryBenchmarkConfig, b: &QueryBenchmarkConfig) -> bool {
    a.player == b.player
        && a.since_year == b.since_year
        && a.position_fen == b.position_fen
        && a.page_size == b.page_size
        && a.membership_limit == b.membership_limit
        && a.runs == b.runs
}
fn query_lanes(
    lanes: &mut [Lane],
    stage: &SuiteStage,
    config: &QueryBenchmarkConfig,
    prefix: &SelectedPrefix,
    user: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    for lane in lanes.iter_mut() {
        if !accepted(lane.report.status) {
            continue;
        }
        fail_if_interrupted(stage, user)?;
        let r = benchmark_queries_in(
            lane.query_path.as_ref().expect("admitted query path"),
            lane.report.format,
            config.clone(),
            stage.cancel(),
            &mut *progress,
            Some(stage.root()),
            false,
        );
        fail_if_interrupted(stage, user)?;
        match r {
            Ok(report) => {
                // A valid individual report must still use the exact corpus
                // and fixed query configuration. Source metadata projection
                // can be scoped; selected record identities may not change.
                if !query_config_matches(&report.config, config)
                    || report.source_coverage.games != prefix.records
                    || report.source_coverage.slots != prefix.records
                {
                    lane.report.query_cases=OPERATIONS.iter().map(|op|empty_query_case(op,BenchmarkStatus::Invalid,"Query source coverage or configuration differs from the admitted canonical corpus")).collect();
                } else {
                    lane.report.query_report = Some(report);
                }
            }
            Err(e) => {
                lane.report.query_cases = OPERATIONS
                    .iter()
                    .map(|op| empty_query_case(op, BenchmarkStatus::Invalid, &e.message))
                    .collect();
            }
        }
        // Record final stored family footprint after read/query handles close.
        let (bytes, aux) = storage(lane)?;
        lane.report.storage_bytes = Some(bytes);
        lane.report.storage_auxiliary_bytes = Some(aux);
    }
    compare_queries(lanes);
    Ok(())
}
fn empty_query_case(
    operation: &str,
    status: BenchmarkStatus,
    reason: &str,
) -> FormatSuiteQueryCase {
    FormatSuiteQueryCase {
        operation: operation.into(),
        status,
        reason: Some(reason.into()),
        membership_sha256: None,
        explorer_sha256: None,
        median_count_or_statistics_seconds: None,
        median_first_page_seconds: None,
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct QueryProof {
    count: u64,
    first_page_rows: usize,
    sequence: String,
    explorer: Option<String>,
}
fn proof(c: &QueryBenchCase, opening: bool) -> Option<QueryProof> {
    if !accepted(c.status)
        || !c.full_membership_verified
        || c.observed_count != c.expected_count
        || c.observed_membership_sha256.is_none()
        || c.observed_membership_sha256 != c.expected_membership_sha256
        || c.median_count_or_statistics_seconds.is_none()
        || c.median_first_page_seconds.is_none()
    {
        return None;
    }
    let explorer = if opening {
        if c.expected_explorer_sha256 != c.observed_explorer_sha256 {
            return None;
        }
        Some(c.observed_explorer_sha256.clone()?)
    } else {
        None
    };
    Some(QueryProof {
        count: c.observed_count?,
        first_page_rows: c.first_page_rows,
        sequence: c.verified_sequence_membership_sha256.clone()?,
        explorer,
    })
}
fn compare_queries(lanes: &mut [Lane]) {
    for (order, operation) in OPERATIONS.into_iter().enumerate() {
        let opening = order == 5;
        // Only independently fully verified results can take part. The
        // source-local ID digests intentionally differ across formats.
        let candidates: Vec<_> = lanes
            .iter()
            .filter_map(|l| {
                let case = l
                    .report
                    .query_report
                    .as_ref()?
                    .cases
                    .iter()
                    .find(|c| c.operation == operation)?;
                Some((proof(case, opening)?, case.pgn_native_star_result_count))
            })
            .collect();
        let first = candidates.first().map(|(p, _)| p);
        let mismatch = first.is_some_and(|p| candidates.iter().any(|(other, _)| other != p));
        let mut native = candidates
            .iter()
            .filter(|(_, stars)| *stars == 0)
            .map(|(p, _)| p);
        let native_parity = native
            .next()
            .is_some_and(|p| native.all(|other| other == p));
        let known_star_mismatch = opening
            && mismatch
            && candidates.iter().filter(|(_, stars)| *stars > 0).count() == 1
            && native_parity
            && first.is_some_and(|p| {
                candidates.iter().all(|(other, _)| {
                    other.count == p.count
                        && other.first_page_rows == p.first_page_rows
                        && other.sequence == p.sequence
                })
            });
        for lane in lanes.iter_mut() {
            if lane
                .report
                .query_cases
                .iter()
                .any(|c| c.operation == operation)
            {
                continue;
            }
            let queried = lane
                .report
                .query_report
                .as_ref()
                .and_then(|r| r.cases.iter().find(|c| c.operation == operation));
            let mut out = if let Some(c) = queried {
                let Some(p) = proof(c, opening) else {
                    let status = if accepted(c.status) {
                        BenchmarkStatus::Invalid
                    } else {
                        c.status
                    };
                    let reason = c.reason.as_deref().unwrap_or(
                        "Native result lacks exact full verification or complete timing evidence",
                    );
                    lane.report
                        .query_cases
                        .push(empty_query_case(operation, status, reason));
                    continue;
                };
                if mismatch {
                    let (status, reason) = if known_star_mismatch {
                        (
                            BenchmarkStatus::Scoped,
                            "Same ordered membership, but PGN native star-result score policy and/or aggregate differ. Explorer statistics are not equivalent across these lanes; no comparative timing.",
                        )
                    } else {
                        (
                            BenchmarkStatus::Invalid,
                            "Different verified sequence membership/count/first-page or explorer aggregate across the same canonical corpus; no comparative timing.",
                        )
                    };
                    let mut r = empty_query_case(operation, status, reason);
                    r.membership_sha256 = Some(p.sequence);
                    r.explorer_sha256 = p.explorer;
                    r
                } else if candidates.len() < 2 {
                    let mut r = empty_query_case(
                        operation,
                        BenchmarkStatus::Unavailable,
                        "Only one independently verified equivalent workload; see original per-format report, no comparison",
                    );
                    r.membership_sha256 = Some(p.sequence);
                    r.explorer_sha256 = p.explorer;
                    r
                } else {
                    FormatSuiteQueryCase{operation:operation.into(),status:c.status,reason:Some("Exact same-corpus verified membership and applicable aggregate; independently warmed query trials, not a paired speed ranking".into()),
                        membership_sha256:Some(p.sequence),explorer_sha256:p.explorer,
                        median_count_or_statistics_seconds:c.median_count_or_statistics_seconds,median_first_page_seconds:c.median_first_page_seconds}
                }
            } else {
                empty_query_case(
                    operation,
                    if accepted(lane.report.status) {
                        BenchmarkStatus::Unavailable
                    } else {
                        lane.report.status
                    },
                    lane.report
                        .reason
                        .as_deref()
                        .unwrap_or("Query workload unavailable"),
                )
            };
            // Preserve a native scope reason separately from cross-format status.
            if let Some(reason) = queried.and_then(|c| c.reason.as_ref()) {
                out.reason = Some(format!(
                    "{}; native scope: {reason}",
                    out.reason.as_deref().unwrap_or_default()
                ));
            }
            lane.report.query_cases.push(out);
        }
    }
}

pub fn benchmark_formats(
    source: &Path,
    config: FormatSuiteConfig,
    cancel: &Cancel,
    progress: impl FnMut(Progress),
) -> Result<FormatSuiteReport> {
    cancel.check()?;
    if !(1..=MAX_RECORDS).contains(&config.record_limit)
        || !(1..=9).contains(&config.runs)
        || !(1..=MAX_SCRATCH).contains(&config.scratch_budget_bytes)
    {
        return Err(fail(
            "Format suite requires records 1..10000000, trials 1..9 and a positive scratch budget up to 64 GiB",
        ));
    }
    if !config.formats.contains(&Format::Pgn)
        || config.formats.len() < 2
        || config.formats.iter().enumerate().any(|(i, f)| {
            config.formats[..i].contains(f)
                || !matches!(
                    f,
                    Format::Pgn
                        | Format::PlyByte
                        | Format::Scid4
                        | Format::ChessBase
                        | Format::ChessBase2
                )
        })
    {
        return Err(fail(
            "Format suite requires PGN baseline and at least one distinct supported native output format",
        ));
    }
    if crate::detect(source)? != Format::Pgn {
        return Err(fail("Format suite starts from strict authored PGN only"));
    }
    if !(1..=1000).contains(&config.query.page_size)
        || !(1..=MAX_RECORDS).contains(&config.query.membership_limit)
        || !(1..=9999).contains(&config.query.since_year)
        || config
            .query
            .player
            .as_ref()
            .is_some_and(|n| n.len() > 16384 || Needle::new(n, TextMatch::Exact).is_none())
        || gigachess::fen::parse_fen(&config.query.position_fen).is_err()
    {
        return Err(fail(
            "Invalid format-suite query configuration: page 1..1000, membership cap 1..10000000, valid year/name/FEN required",
        ));
    }
    let stage = SuiteStage::new(&config.scratch_parent, config.scratch_budget_bytes, cancel)?;
    let result = run_suite(source, config, &stage, cancel, progress);
    let cleanup = stage.close();
    match (result, cleanup) {
        (Ok(mut report), Ok(())) => {
            report.scratch_cleaned = true;
            Ok(report)
        }
        (Ok(mut report), Err(e)) => {
            report.scratch_cleanup_warning = Some(e.message);
            Ok(report)
        }
        (Err(error), Ok(())) => Err(error),
        (Err(mut error), Err(cleanup)) => {
            error.message.push_str(&format!(
                "; scratch cleanup also failed: {}",
                cleanup.message
            ));
            Err(error)
        }
    }
}
fn run_suite(
    source: &Path,
    mut config: FormatSuiteConfig,
    stage: &SuiteStage,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<FormatSuiteReport> {
    let canonical = stage.root().join("canonical.pgn");
    let start = Instant::now();
    let prefix = select_prefix(
        source,
        &canonical,
        config.record_limit,
        config.scratch_budget_bytes,
        MAX_SOURCE_BYTES,
        stage.cancel(),
        &mut progress,
    )
    .map_err(|e| translate_failure(stage, cancel, e))?;
    fail_if_interrupted(stage, cancel)?;
    if prefix.records == 0 {
        return Err(fail("No complete authored PGN games selected"));
    }
    let canonicalization_seconds = start.elapsed().as_secs_f64();
    config.query.runs = config.runs;
    // One reference-derived player only. If the first record is unnamed,
    // none of the lanes silently selects another player's name.
    if config.query.player.is_none() {
        config.query.player = crate::inspect(&canonical, Format::Pgn, 1, stage.cancel())
            .map_err(|e| translate_failure(stage, cancel, e))?
            .preview
            .into_iter()
            .find_map(|p| p.white.or(p.black))
            .filter(|n| Needle::new(n, TextMatch::Exact).is_some());
    }
    let annotated = if config
        .formats
        .iter()
        .any(|f| matches!(f, Format::ChessBase | Format::ChessBase2))
    {
        has_annotations(&canonical, stage.cancel())
            .map_err(|e| translate_failure(stage, cancel, e))?
    } else {
        false
    };
    let mut lanes: Vec<_> = config.formats.iter().copied().map(initial_lane).collect();
    // The selected list can be any order, but PGN is always the same fixed
    // canonical baseline and each build happens once on isolated output.
    let context = BuildContext {
        stage,
        source: &canonical,
        prefix: &prefix,
        annotated,
        helper: config.brett_helper.as_deref(),
        user: cancel,
    };
    for lane in &mut lanes {
        build_lane(lane, &context, &mut progress)?;
    }
    read_trials(
        &mut lanes,
        stage,
        &prefix,
        config.runs,
        cancel,
        &mut progress,
    )?;
    query_lanes(
        &mut lanes,
        stage,
        &config.query,
        &prefix,
        cancel,
        &mut progress,
    )?;
    fail_if_interrupted(stage, cancel)?;
    verify_original(source, &prefix, stage.cancel())
        .map_err(|e| translate_failure(stage, cancel, e))?;
    fail_if_interrupted(stage, cancel)?;
    Ok(FormatSuiteReport{
        schema_version:1, requested_records:config.record_limit,selected_records:prefix.records,
        source_exhausted:prefix.source_exhausted,source_bytes:prefix.source_bytes,source_sha256:prefix.source_sha256,
        canonical_bytes:prefix.canonical_bytes,canonical_sha256:prefix.logical_digest,
        canonical_digest_schema:"plybridge-logical-v2-sha256 (strict authored portable Game, ordered)".into(),
        canonicalization_seconds,source_unchanged:true,scratch_budget_bytes:config.scratch_budget_bytes,scratch_reserve_bytes:crate::format_suite_stage::safety_reserve(config.scratch_budget_bytes),scratch_cleaned:false,scratch_cleanup_warning:None,query_config:config.query,
        methodology:"Strict first-N authored PGN records, canonicalized then independently reopened, original file SHA256 before/after (streamed original input cap 128 GiB; source_exhausted means EOF actually observed, false at exact cap). All fresh native families verified with zero authored loss; only admitted target-generated SI4/Brett metadata normalized. Build is verified end-to-end once, not a repeated write ranking; PGN canonicalization is separate. Storage is logical regular-file length (not filesystem allocated blocks), including persistent family and native auxiliary bytes; disposable PGN query index bytes separately reported. Full read is fresh native handle + complete normalized logical SHA256, one warmup and rotating format order, OS cache may be warm. Query work uses one fixed configuration and independent full streamed oracle, exact per-source membership, same-corpus sequence and explorer evidence; independently warmed trials, not paired speed rankings. Unsupported, unverified or mismatched operations are never ranked. Scratch guard is observed (not preallocated hard quota); minimum free-space reserve is max(1 GiB, selected byte budget/8). No output is uploaded. Owned scratch cleanup is checked before successful return and any residue is reported.".into(),
        lanes:lanes.into_iter().map(|l|l.report).collect(),
    })
}

/// Export only the local result receipt, atomically create a new destination.
/// Never truncate a user-selected existing file.
pub fn export_format_suite_receipt(path: &Path, report: &FormatSuiteReport) -> Result<()> {
    crate::export_json_receipt(path, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_count_different_moves_do_not_share_digest() {
        let td = tempfile::tempdir().unwrap();
        let a = td.path().join("a.pgn");
        let b = td.path().join("b.pgn");
        fs::write(&a, b"[Result \"1-0\"]\n\n1. e4 e5 1-0\n").unwrap();
        fs::write(&b, b"[Result \"1-0\"]\n\n1. d4 d5 1-0\n").unwrap();
        let c = Cancel::default();
        let a = strict_read(&a, Format::Pgn, &c).unwrap().finish();
        let b = strict_read(&b, Format::Pgn, &c).unwrap().finish();
        assert_eq!(a.0, b.0);
        assert_ne!(a.1, b.1);
    }
    fn fake_report(
        format: Format,
        sequence: &str,
        aggregate: Option<&str>,
        star_count: u64,
    ) -> QueryBenchmarkReport {
        let operation = if aggregate.is_some() {
            OPERATIONS[5]
        } else {
            OPERATIONS[0]
        };
        QueryBenchmarkReport {
            schema_version: 1,
            driver: format.driver(),
            config: QueryBenchmarkConfig::default(),
            source_coverage: SourceCoverage::default(),
            oracle_seconds: 0.,
            preparation_seconds: None,
            preparation: String::new(),
            disposable_index_bytes: None,
            disposable_peak_scratch_bytes: None,
            methodology: String::new(),
            membership_digest_schema: String::new(),
            cases: vec![QueryBenchCase {
                operation: operation.into(),
                status: BenchmarkStatus::Valid,
                reason: None,
                expected_count: Some(2),
                observed_count: Some(2),
                expected_membership_sha256: Some("source-id".into()),
                observed_membership_sha256: Some("source-id".into()),
                verified_sequence_membership_sha256: Some(sequence.into()),
                full_membership_verified: true,
                first_page_rows: 2,
                explorer_buckets: aggregate.map(|_| 2),
                expected_explorer_sha256: aggregate.map(String::from),
                observed_explorer_sha256: aggregate.map(String::from),
                pgn_native_star_result_count: star_count,
                full_verification_seconds: Some(0.),
                trials: vec![],
                median_count_or_statistics_seconds: Some(0.1),
                median_first_page_seconds: Some(0.1),
            }],
        }
    }
    #[test]
    fn cross_format_same_count_different_membership_is_invalid() {
        let mut lanes = vec![initial_lane(Format::Pgn), initial_lane(Format::PlyByte)];
        lanes[0].report.query_report = Some(fake_report(Format::Pgn, "a", None, 0));
        lanes[1].report.query_report = Some(fake_report(Format::PlyByte, "b", None, 0));
        compare_queries(&mut lanes);
        for lane in lanes {
            let c = &lane.report.query_cases[0];
            assert_eq!(c.status, BenchmarkStatus::Invalid);
            assert!(c.median_count_or_statistics_seconds.is_none());
        }
    }
    #[test]
    fn star_policy_not_used_to_excuse_unrelated_native_mismatch() {
        let mut lanes = vec![
            initial_lane(Format::Pgn),
            initial_lane(Format::PlyByte),
            initial_lane(Format::Scid4),
        ];
        lanes[0].report.query_report = Some(fake_report(Format::Pgn, "a", Some("star"), 1));
        lanes[1].report.query_report = Some(fake_report(Format::PlyByte, "a", Some("native-1"), 0));
        lanes[2].report.query_report = Some(fake_report(Format::Scid4, "a", Some("native-2"), 0));
        compare_queries(&mut lanes);
        assert!(
            lanes
                .iter()
                .all(|l| l.report.query_cases[5].status == BenchmarkStatus::Invalid)
        );
    }
}
