#![deny(unsafe_code)]
// The Windows no-replace directory commit has a single, audited FFI boundary.
//! Local conversion orchestration over native records. No chess model of our own.
pub use plybyte::Cancel;
mod benchmark;
mod brett_write;
mod format_suite;
mod format_suite_stage;
mod native_sources;
mod query_benchmark;
mod reference_benchmark;
mod si4_output;
mod write_benchmark;
pub use benchmark::{
    BenchmarkReport, BenchmarkStatus, DriverAdmission, benchmark_read, driver_registry,
};
pub use brett_write::{
    BrettWritePlan, BrettWriteReceipt, BrettWriteVerification, execute_brett_write,
    export_brett_receipt, plan_brett_write, verify_brett_write,
};
pub use format_suite::{
    FormatSuiteConfig, FormatSuiteLane, FormatSuiteQueryCase, FormatSuiteReport, benchmark_formats,
    export_format_suite_receipt,
};
pub use native_sources::SourceCoverage;
use plybyte::{
    Error as NativeError, GameId, NativeDatabase, NativeOptions, ProfileOptions,
    Result as NativeResult, pgn,
    records::{PlayableRecord, RecordAttributes},
};
pub use query_benchmark::{
    QueryBenchCase, QueryBenchTrial, QueryBenchmarkConfig, QueryBenchmarkReport, benchmark_queries,
};
pub use reference_benchmark::{ReferenceBackend, benchmark_export, benchmark_scid_export};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};
pub use write_benchmark::benchmark_si4_write;

/// Explicit native worker stack for GUI and CLI. Windows executable main stacks
/// can be smaller than Rust test-thread stacks; native decoding and verification
/// must run on a consistently sized worker, not the UI or process main thread.
pub const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, Failure>;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Failure {
    pub message: String,
    pub cancelled: bool,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}
impl From<NativeError> for Failure {
    fn from(e: NativeError) -> Self {
        Self {
            cancelled: matches!(e, NativeError::Cancelled),
            message: e.to_string(),
        }
    }
}
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        fail(e.to_string())
    }
}
fn fail(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        cancelled: false,
    }
}
fn native(e: impl std::fmt::Display) -> NativeError {
    NativeError::Io(e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Pgn,
    #[serde(rename = "plybyte")]
    PlyByte,
    ChessBase,
    ChessBase2,
    ChessBaseArchive,
    Scid3,
    Scid4,
    Scid5,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pgn => "pgn",
            Self::PlyByte => "pbyte",
            Self::ChessBase => "cbh",
            Self::ChessBase2 => "2cbh",
            Self::ChessBaseArchive => "cbv",
            Self::Scid3 => "si3",
            Self::Scid4 => "si4",
            Self::Scid5 => "si5",
        }
    }
    pub fn other(self) -> Self {
        match self {
            Self::Pgn => Self::PlyByte,
            _ => Self::Pgn,
        }
    }
    pub fn writable(self) -> bool {
        matches!(self, Self::Pgn | Self::PlyByte)
            || (self == Self::Scid4 && si4_output::available())
    }
    pub fn native_source(self) -> bool {
        matches!(
            self,
            Self::ChessBase
                | Self::ChessBase2
                | Self::ChessBaseArchive
                | Self::Scid3
                | Self::Scid4
                | Self::Scid5
        )
    }
    pub fn driver(self) -> Driver {
        let mut capabilities = vec![
            Capability::Headers,
            Capability::Moves,
            Capability::Comments,
            Capability::Nags,
            Capability::NestedVariations,
            Capability::CustomStarts,
            Capability::Chess960,
            Capability::NullMoves,
        ];
        let limitations = match self {
            Self::Pgn => vec![
                "UTF-8 PGN; explicit result and consistent supplied move indicators required; unknown variants rejected".into(),
                "Logical content, not PGN spelling, whitespace, tag order or unknown-value spelling".into(),
                "Native-only facts and entity IDs are not representable".into(),
            ],
            Self::PlyByte => {
                capabilities.extend([Capability::NativeEntityIds, Capability::NativeRecordFacts]);
                vec![
                    "Pre-1.0 single-file native format; lock/ownership sidecars may be created on read-only open".into(),
                    "16 GiB default map bound; 120 second native read lease".into(),
                ]
            }
            Self::ChessBase | Self::ChessBase2 => vec!["Native read-only ChessBase game family; select the header and retain all companions.".into(), "Projection cannot represent every native metadata/annotation fact. Explicit consent required; corrupt playable records fail.".into()],
            Self::ChessBaseArchive => vec!["Read-only single-family CBV/CBZ, unencrypted only. 64 MiB per member and 512 MiB total decompressed bound; larger archives require external extraction.".into(), "Explicit projection consent required; no native asset or proprietary metadata round-trip claim.".into()],
            Self::Scid3 | Self::Scid5 => vec!["Read-only native SCID game family; UTF-8 names, active records only. Deleted slots are counted and require explicit consent to omit.".into()],
            Self::Scid4 => vec!["Native SCID read; active records only, UTF-8 names. Fresh output is a new directory containing database.si4, database.sg4 and database.sn4.".into(), "Strict portable authored facts only; explicit SCID portable projection counts native-only facts/IDs and excluded slots. Other unsupported fields or variants are refused.".into(), "SCID4 format limits: fewer than 16,777,215 games, game-body offset below 4 GiB; no 10M scale claim. Whole-family no-replace publication requires a supported filesystem.".into()],
        };
        Driver {
            format: self,
            id: match self {
                Self::Pgn => "pgnvault-plybyte-interchange",
                Self::PlyByte => "plybyte-native",
                Self::ChessBase | Self::ChessBase2 | Self::ChessBaseArchive => "cbvault-native",
                Self::Scid3 | Self::Scid4 | Self::Scid5 => "scidvault-native",
            }
            .into(),
            version: match self {
                Self::Pgn => "0.4.1 (via PlyByte 0.4.0)",
                Self::PlyByte => "0.4.0",
                Self::ChessBase | Self::ChessBase2 | Self::ChessBaseArchive => "0.10.1",
                _ => "0.3.1",
            }
            .into(),
            read: true,
            write: self.writable(),
            capabilities,
            limitations,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Headers,
    Moves,
    Comments,
    Nags,
    NestedVariations,
    CustomStarts,
    Chess960,
    NullMoves,
    NativeEntityIds,
    NativeRecordFacts,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Driver {
    pub format: Format,
    pub id: String,
    pub version: String,
    pub read: bool,
    pub write: bool,
    pub capabilities: Vec<Capability>,
    pub limitations: Vec<String>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    #[default]
    Strict,
    DropEntityIds,
    /// Explicitly consent to the documented native-source projection and omitted
    /// inactive/nonplayable slots. For PGN also drops native-only attributes/IDs.
    NativeProjection,
    /// Explicitly authorize the fresh SI4 writer's portable source projection;
    /// source-native attributes, IDs and inactive/nonplayable slots counted.
    Scid4PortableProjection,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preview {
    pub ordinal: u64,
    pub white: Option<String>,
    pub black: Option<String>,
    pub event: Option<String>,
    pub result: String,
    pub plies: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inspection {
    pub driver: Driver,
    pub record_count: Option<u64>,
    pub preview: Vec<Preview>,
    pub preview_complete: bool,
    pub native_format_revision: Option<u32>,
    pub warnings: Vec<String>,
    pub source_coverage: SourceCoverage,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub source_driver: Driver,
    pub destination_driver: Driver,
    pub policy: Policy,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Writing,
    Verifying,
    Finalizing,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Progress {
    pub phase: Phase,
    pub records: u64,
    /// Exact expected record count for this phase, when known from this operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_records: Option<u64>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Losses {
    pub records: u64,
    pub fields: u64,
    pub white_ids: u64,
    pub black_ids: u64,
    pub event_ids: u64,
    pub site_ids: u64,
    pub examples: Vec<String>,
    pub native_attribute_fields: BTreeMap<String, u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verification {
    pub equal: bool,
    pub source_records: u64,
    pub destination_records: u64,
    pub source_digest: String,
    pub destination_digest: String,
    pub digest_schema: String,
    pub policy: Policy,
    pub permitted_losses: Losses,
    pub source_coverage: SourceCoverage,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed,
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalExecution {
    pub driver: String,
    pub executable_sha256: String,
    pub configuration: String,
    pub source_family_bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub plan: Plan,
    pub outcome: Outcome,
    pub written_records: u64,
    pub losses: Losses,
    pub source_coverage: SourceCoverage,
    pub verification: Option<Verification>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub staging_residue: Option<PathBuf>,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_execution: Option<ExternalExecution>,
}

/// Route a new output path. There is deliberately no content to detect yet.
pub fn destination_format(path: &Path) -> Result<Format> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if ext.eq_ignore_ascii_case("pgn") {
        Ok(Format::Pgn)
    } else if ext.eq_ignore_ascii_case("pbyte") {
        Ok(Format::PlyByte)
    } else if ext.eq_ignore_ascii_case("scid4") {
        Ok(Format::Scid4)
    } else {
        Err(fail(
            "Select .pgn, .pbyte, or a new .scid4 folder; or specify the destination format explicitly",
        ))
    }
}
/// Inspect a bounded content prefix. LMDB's magic identifies a native candidate,
/// not proof that it is PlyByte: the native open validates the format revision,
/// tables, and record content. Text is a PGN candidate validated by the parser.
pub fn detect(path: &Path) -> Result<Format> {
    if !path.metadata()?.is_file() {
        return Err(fail(
            "Source must be a regular file; for a SCID folder select database.si4",
        ));
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let native = match ext.as_str() {
        "cbh" => Some(Format::ChessBase),
        "2cbh" => Some(Format::ChessBase2),
        "cbv" | "cbz" => Some(Format::ChessBaseArchive),
        "si3" => Some(Format::Scid3),
        "si4" => Some(Format::Scid4),
        "si5" => Some(Format::Scid5),
        _ => None,
    };
    if let Some(format) = native {
        return Ok(format);
    }
    if ext == "scid4" {
        return Err(fail(
            "A .scid4 output is a folder; select its database.si4 index",
        ));
    }
    if matches!(ext.as_str(), "plybyte" | "pb") {
        return Err(fail(
            "Legacy preview PlyByte extension is not the published .pbyte format; use the original reader to migrate.",
        ));
    }
    let mut prefix = Vec::with_capacity(4096);
    File::open(path)?.take(4096).read_to_end(&mut prefix)?;
    if prefix.get(24..28) == Some(&[0xde, 0xc0, 0xef, 0xbe]) {
        return Ok(Format::PlyByte);
    }
    if prefix.is_empty() {
        return destination_format(path).or(Ok(Format::Pgn));
    }
    // A UTF-8 character may straddle the bounded read boundary.
    let utf8 = match std::str::from_utf8(&prefix) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    };
    if utf8 && !prefix.iter().any(|b| *b < 32 && !b.is_ascii_whitespace()) {
        return Ok(Format::Pgn);
    }
    // Preserve a useful native reader error for damaged named native files.
    if destination_format(path).ok() == Some(Format::PlyByte) {
        return Ok(Format::PlyByte);
    }
    Err(fail(
        "Unrecognized binary or non-UTF-8 source; select a supported source header or archive",
    ))
}
fn open_read(path: &Path) -> NativeResult<NativeDatabase> {
    NativeDatabase::open_read_only(
        &path.canonicalize().map_err(native)?,
        NativeOptions::default(),
    )
}
fn visit(
    path: &Path,
    format: Format,
    cancel: &Cancel,
    f: impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    visit_accounted(path, format, cancel, &mut SourceCoverage::default(), f)
}
fn visit_accounted(
    path: &Path,
    format: Format,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    mut f: impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    if format.native_source() {
        return native_sources::visit_native(path, format, cancel, coverage, f);
    }
    let mut accept = |r: PlayableRecord| {
        coverage.playable(&r);
        f(r)
    };
    match format {
        Format::Pgn => {
            pgn::read_pgn(
                BufReader::new(File::open(path).map_err(native)?),
                cancel,
                |game| {
                    let attributes = RecordAttributes::authored(&game)?;
                    accept(PlayableRecord { game, attributes })
                },
            )?;
            Ok(())
        }
        Format::PlyByte => {
            let db = open_read(path)?;
            let result = db.read(cancel, |s| {
                let expected = s.count()?;
                let mut count = 0;
                s.visit(|record| {
                    accept(record)?;
                    count += 1;
                    Ok(())
                })?;
                if count != expected {
                    return Err(NativeError::Corrupt(
                        "Native snapshot count differs from visited records".into(),
                    ));
                }
                Ok(())
            });
            db.close();
            result
        }
        _ => Err(NativeError::Unsupported("source adapter")),
    }
}
pub fn inspect(path: &Path, format: Format, limit: usize, cancel: &Cancel) -> Result<Inspection> {
    let limit = limit.clamp(1, 200);
    let mut out = Inspection {
        driver: format.driver(),
        record_count: None,
        preview: vec![],
        preview_complete: false,
        native_format_revision: None,
        warnings: vec![],
        source_coverage: SourceCoverage::default(),
    };
    let mut stopped = false;
    let mut collect = |r: PlayableRecord| {
        if out.preview.len() >= limit {
            stopped = true;
            return Err(NativeError::Cancelled);
        }
        let h = r.game.header;
        out.preview.push(Preview {
            ordinal: out.preview.len() as u64 + 1,
            white: h.white.name,
            black: h.black.name,
            event: h.event.name,
            result: format!("{:?}", h.result),
            plies: h.mainline_plies,
        });
        Ok(())
    };
    let status = match format {
        Format::Pgn => {
            visit_accounted(path, format, cancel, &mut out.source_coverage, &mut collect)
        }
        Format::PlyByte => {
            let db = open_read(path)?;
            out.native_format_revision = Some(db.capabilities(cancel)?.format_revision);
            let result = db.read(cancel, |s| {
                out.record_count = Some(s.count()?);
                s.visit(|r| {
                    out.source_coverage.playable(&r);
                    collect(r)
                })
            });
            db.close();
            result
        }
        _ => visit_accounted(path, format, cancel, &mut out.source_coverage, &mut collect),
    };
    match status {
        Ok(()) => {
            out.preview_complete = true;
            if out.record_count.is_none() {
                out.record_count = Some(out.preview.len() as u64);
            }
        }
        Err(NativeError::Cancelled) if stopped => {
            cancel.check()?;
            out.warnings
                .push("Preview is bounded; later records have not been checked.".into());
        }
        Err(e) => return Err(e.into()),
    }
    if out.source_coverage.requires_projection_consent() {
        out.warnings.push("Observed source coverage includes omissions or inactive/nonplayable slots; review the explicit projection policy before converting.".into());
    }
    Ok(out)
}
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
fn absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(fail(format!(
            "Destination already exists: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub fn plan(
    source: &Path,
    source_format: Format,
    destination: &Path,
    destination_format: Format,
    policy: Policy,
) -> Result<Plan> {
    if source_format == destination_format || !destination_format.writable() {
        return Err(fail(
            "Choose a different writable destination (.pgn, .pbyte or a fresh SCID4 folder).",
        ));
    }
    validate_policy(source_format, destination_format, policy)?;
    if destination_format == Format::Scid4
        && destination
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("si4"))
    {
        return Err(fail(
            "SI4 output is a new folder, not an individual .si4 index. Choose a folder name or .scid4 suffix.",
        ));
    }
    let source = source.canonicalize()?;
    if !source.is_file() {
        return Err(fail("Source must be a regular file"));
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let destination = parent.join(
        destination
            .file_name()
            .ok_or_else(|| fail("Destination filename required"))?,
    );
    if source == destination {
        return Err(fail("Source and destination collide"));
    }
    absent(&destination)?;
    if destination_format == Format::PlyByte {
        absent(&sidecar(&destination, "-lock"))?;
        absent(&sidecar(&destination, ".plybyte-owner"))?;
    }
    Ok(Plan {
        source,
        destination,
        source_driver: source_format.driver(),
        destination_driver: destination_format.driver(),
        policy,
        warnings: vec![
            "Path preflight only; full content and fidelity are checked while streaming and reopening the staged output.".into(),
            "Game IDs are source-local; verification compares record order and logical content, not physical IDs or formatting.".into(),
        ],
    })
}
fn validate_policy(source: Format, target: Format, policy: Policy) -> Result<()> {
    if policy == Policy::DropEntityIds && target != Format::Pgn {
        return Err(fail("Entity ID loss consent is only valid for PGN output"));
    }
    if policy == Policy::Scid4PortableProjection
        && (target != Format::Scid4 || !(source.native_source() || source == Format::PlyByte))
    {
        return Err(fail(
            "SCID portable projection is valid only for a fresh SI4 destination from native record sources.",
        ));
    }
    if policy == Policy::NativeProjection && (!source.native_source() || target == Format::Scid4) {
        return Err(fail(
            "Native projection consent applies only to ChessBase/SCID source routes other than fresh SI4; for SI4 use explicit SCID portable projection.",
        ));
    }
    if matches!(
        source,
        Format::ChessBase | Format::ChessBase2 | Format::ChessBaseArchive
    ) && !matches!(
        policy,
        Policy::NativeProjection | Policy::Scid4PortableProjection
    ) {
        return Err(fail(
            "ChessBase has incomplete native metadata coverage; authorize the explicit native projection or choose another source.",
        ));
    }
    Ok(())
}
fn validate_coverage(c: &SourceCoverage, policy: Policy) -> Result<()> {
    if !matches!(
        policy,
        Policy::NativeProjection | Policy::Scid4PortableProjection
    ) && c.requires_projection_consent()
    {
        return Err(fail(
            "Source contains non-represented coverage or inactive/nonplayable slots; explicit native projection consent is required.",
        ));
    }
    Ok(())
}
/// Canonical logical digest excludes source-local game IDs, not entity IDs.
/// Start representations are normalized to the native board bytes, not SAN/FEN.
struct Logical {
    count: u64,
    sha: Sha256,
}
impl Logical {
    fn new() -> Self {
        Self {
            count: 0,
            sha: Sha256::new(),
        }
    }
    fn add(&mut self, r: &PlayableRecord) -> NativeResult<()> {
        self.add_internal::<false>(r).map(|_| ())
    }
    // Count the canonical serialized payload while hashing it, without a
    // second allocation or traversal. This is a staging admission estimate,
    // not an assertion that heap consumption equals serialization size.
    fn add_sized(&mut self, r: &PlayableRecord) -> NativeResult<usize> {
        self.add_internal::<true>(r)
    }
    // Compile out byte accounting from all read-only and verification paths.
    fn add_internal<const TRACK_BYTES: bool>(&mut self, r: &PlayableRecord) -> NativeResult<usize> {
        let mut header = r.game.header.clone();
        header.id = GameId(0);
        let board = r.game.start.board()?.to_board96().map_err(native)?;
        struct HashWriter<'a, const TRACK: bool> {
            sha: &'a mut Sha256,
            bytes: usize,
        }
        impl<const TRACK: bool> Write for HashWriter<'_, TRACK> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if TRACK {
                    self.bytes = self.bytes.checked_add(bytes.len()).ok_or_else(|| {
                        std::io::Error::other("Logical payload byte count overflow")
                    })?;
                }
                self.sha.update(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        // SCID's origin.source is explicitly a random/time-dependent handle
        // namespace, not persistent file identity. Normalize only that nonce
        // for SCID index/encoding v1 in the verification digest. Preserve
        // source-record ID, origin presence/generation, schema and raw bytes;
        // the stored native record itself is unchanged.
        fn normalize(p: &mut chessdb::metadata::SourceProvenance) {
            if p.namespace() == "forceply.scidvault"
                && p.revision() == 1
                && matches!(
                    p.schema(),
                    "si3-index" | "si4-index" | "si5-index" | "text-encoding"
                )
                && let Some(mut o) = p.view().origin
            {
                o.source = [0; 16];
                *p = p.clone().with_origin(o);
            }
        }
        let is_scid = |p: &chessdb::metadata::SourceProvenance| {
            p.namespace() == "forceply.scidvault" && p.view().origin.is_some()
        };
        let mut normalized = None;
        if r.attributes.provenance.as_ref().is_some_and(is_scid)
            || r.attributes
                .additional
                .as_ref()
                .and_then(|a| a.details.as_ref())
                .is_some_and(|d| d.provenance.iter().any(is_scid))
        {
            let mut a = r.attributes.clone();
            if let Some(p) = &mut a.provenance {
                normalize(p);
            }
            if let Some(d) = a.additional.as_mut().and_then(|a| a.details.as_mut()) {
                for p in &mut d.provenance {
                    normalize(p);
                }
            }
            normalized = Some(a);
        }
        let attrs = normalized.as_ref().unwrap_or(&r.attributes);
        // Each compact JSON tuple contains no literal newlines; newline
        // framing is unambiguous. This is verification only, not a driver
        // interchange format. The move tree and attributes remain borrowed.
        let mut writer = HashWriter::<TRACK_BYTES> {
            sha: &mut self.sha,
            bytes: 0,
        };
        serde_json::to_writer(
            &mut writer,
            &(&header, board.as_slice(), &r.game.line, attrs),
        )
        .map_err(native)?;
        let framed = writer
            .bytes
            .checked_add(1)
            .ok_or_else(|| native("Logical payload byte count overflow"))?;
        self.sha.update(b"\n");
        self.count += 1;
        Ok(framed)
    }
    fn finish(self) -> (u64, String) {
        (self.count, format!("{:x}", self.sha.finalize()))
    }
}
fn project(
    r: &mut PlayableRecord,
    target: Format,
    policy: Policy,
    losses: &mut Losses,
    ordinal: u64,
) -> NativeResult<()> {
    if target != Format::Pgn {
        return Ok(());
    }
    let authored = RecordAttributes::authored(&r.game)?;
    let mut lost_native = false;
    if r.attributes != authored {
        if policy != Policy::NativeProjection {
            return Err(NativeError::Unsupported(
                "native record facts cannot be represented in PGN",
            ));
        }
        // Count each named attribute group that differs from ordinary PGN.
        let a = &r.attributes;
        let mut groups = vec![];
        macro_rules! changed { ($($field:ident),*) => { $(if a.$field != authored.$field { groups.push(stringify!($field)); })* }; }
        changed!(
            kind,
            names,
            author,
            annotator,
            source,
            eco,
            chess960,
            round,
            subround,
            time_controls,
            provenance,
            additional
        );
        for group in groups {
            *losses
                .native_attribute_fields
                .entry(group.into())
                .or_default() += 1;
            losses.fields += 1;
        }
        lost_native = true;
        r.attributes = authored;
    }
    if matches!(policy, Policy::DropEntityIds | Policy::NativeProjection) {
        let h = &mut r.game.header;
        let mut fields = vec![];
        for (label, entity, count) in [
            ("white", &mut h.white, &mut losses.white_ids),
            ("black", &mut h.black, &mut losses.black_ids),
            ("event", &mut h.event, &mut losses.event_ids),
            ("site", &mut h.site, &mut losses.site_ids),
        ] {
            if entity.id.take().is_some() {
                *count += 1;
                losses.fields += 1;
                fields.push(label);
            }
        }
        if !fields.is_empty() || lost_native {
            losses.records += 1;
            if losses.examples.len() < 10 {
                losses.examples.push(format!(
                    "Record {ordinal}: {}{}",
                    fields.join(", "),
                    if lost_native {
                        " native attribute groups"
                    } else {
                        ""
                    }
                ));
            }
        }
    }
    Ok(())
}
fn comparison(
    a: Logical,
    b: Logical,
    policy: Policy,
    permitted_losses: Losses,
    source_coverage: SourceCoverage,
) -> Verification {
    let (source_records, source_digest) = a.finish();
    let (destination_records, destination_digest) = b.finish();
    Verification {
        equal: source_records == destination_records && source_digest == destination_digest,
        source_records,
        destination_records,
        source_digest,
        destination_digest,
        digest_schema: "plybridge-logical-v2-sha256".into(),
        policy,
        permitted_losses,
        source_coverage,
    }
}
pub fn verify(
    source: &Path,
    source_format: Format,
    destination: &Path,
    destination_format: Format,
    policy: Policy,
    cancel: &Cancel,
) -> Result<Verification> {
    validate_policy(source_format, destination_format, policy)?;
    let mut a = Logical::new();
    let mut losses = Losses::default();
    let mut coverage = SourceCoverage::default();
    visit_accounted(source, source_format, cancel, &mut coverage, |mut r| {
        if destination_format == Format::Scid4 {
            si4_output::prepare_source(&mut r, policy, &mut losses, a.count + 1)?;
        } else {
            project(&mut r, destination_format, policy, &mut losses, a.count + 1)?;
        }
        a.add(&r)
    })?;
    validate_coverage(&coverage, policy)?;
    if destination_format == Format::Scid4 {
        let b = si4_output::destination_digest(destination, cancel, |_| {})?;
        let mut v = comparison(a, b, policy, losses, coverage);
        v.digest_schema = si4_output::DIGEST_SCHEMA.into();
        return Ok(v);
    }
    let mut b = Logical::new();
    visit(destination, destination_format, cancel, |r| b.add(&r))?;
    Ok(comparison(a, b, policy, losses, coverage))
}
pub fn execute(plan: Plan, cancel: &Cancel, progress: impl FnMut(Progress)) -> Receipt {
    execute_selected(plan, None, cancel, progress)
}
/// Explicitly select a trusted independently installed CBTool executable.
pub fn execute_cbtool(
    plan: Plan,
    executable: &Path,
    cancel: &Cancel,
    progress: impl FnMut(Progress),
) -> Receipt {
    execute_selected(plan, Some(executable), cancel, progress)
}
fn execute_selected(
    plan: Plan,
    cbtool: Option<&Path>,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Receipt {
    let start = Instant::now();
    let mut receipt = Receipt {
        schema_version: 2,
        plan,
        outcome: Outcome::Failed,
        written_records: 0,
        losses: Losses::default(),
        source_coverage: SourceCoverage::default(),
        verification: None,
        errors: vec![],
        warnings: vec![],
        staging_residue: None,
        elapsed_ms: 0,
        external_execution: None,
    };
    receipt.warnings.extend(receipt.plan.warnings.clone());
    let result = execute_inner(&mut receipt, cbtool, cancel, &mut progress);
    match result {
        Ok(()) => receipt.outcome = Outcome::Completed,
        Err(e) => {
            receipt.outcome = if e.cancelled {
                Outcome::Cancelled
            } else {
                Outcome::Failed
            };
            receipt.errors.push(e.message);
        }
    }
    receipt.elapsed_ms = start.elapsed().as_millis().min(u64::MAX as u128) as u64;
    receipt
}
fn execute_inner(
    receipt: &mut Receipt,
    cbtool: Option<&Path>,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    cancel.check()?;
    let p = &receipt.plan;
    let p = plan(
        &p.source,
        p.source_driver.format,
        &p.destination,
        p.destination_driver.format,
        p.policy,
    )?;
    if cbtool.is_some()
        && !(matches!(
            p.source_driver.format,
            Format::ChessBase | Format::ChessBase2
        ) && p.destination_driver.format == Format::Pgn
            && p.policy == Policy::NativeProjection)
    {
        return Err(fail(
            "External CBTool conversion requires CBH/2CBH to PGN and explicit native projection consent",
        ));
    }
    let staging = tempfile::Builder::new()
        .prefix(".plybridge-stage-")
        .tempdir_in(
            p.destination
                .parent()
                .ok_or_else(|| fail("Missing destination parent"))?,
        )?;
    let owned_path = staging.path().to_owned();
    let staged = owned_path.join(format!(
        "output.{}",
        p.destination_driver.format.extension()
    ));
    let result = (|| -> Result<()> {
        if let Some(exe) = cbtool {
            reference_benchmark::stage_cbtool_conversion(
                &p,
                exe,
                &owned_path,
                &staged,
                receipt,
                cancel,
                progress,
            )?;
            progress(Progress {
                phase: Phase::Finalizing,
                total_records: None,
                records: receipt.written_records,
            });
            cancel.check()?;
            fs::hard_link(&staged, &p.destination)?;
            return Ok(());
        }
        if p.destination_driver.format == Format::Scid4 {
            progress(Progress {
                phase: Phase::Writing,
                total_records: None,
                records: 0,
            });
            let a = si4_output::stage_family(&p, &staged, receipt, cancel, progress)?;
            si4_output::verify_stage(&p, &staged, a, receipt, cancel, progress)?;
            progress(Progress {
                phase: Phase::Finalizing,
                total_records: None,
                records: receipt.written_records,
            });
            cancel.check()?;
            return si4_output::publish(&staged, &p.destination, receipt);
        }
        let mut a = Logical::new();
        let src = p.source_driver.format;
        let dst = p.destination_driver.format;
        progress(Progress {
            phase: Phase::Writing,
            total_records: None,
            records: 0,
        });
        match dst {
            Format::PlyByte => {
                let db = NativeDatabase::create(
                    &staged,
                    ProfileOptions::COMPACT,
                    NativeOptions::default(),
                )?;
                // The stage is private, with no competing readers or writers.
                // Each transaction remains natively durable; fewer commits
                // amortize fsync and index admission. Bound both records and
                // canonical serialized bytes, isolating an unusually large
                // admitted record rather than rejecting or buffering it with
                // hundreds of others. Native parser and map limits still apply.
                const MAX_RECORDS: usize = 128;
                const PAYLOAD_BUDGET: usize = 4 * 1024 * 1024;
                let imported = (|| -> NativeResult<()> {
                    let mut expected = db.snapshot_id()?;
                    let mut batch = Vec::with_capacity(MAX_RECORDS);
                    let mut bytes = 0usize;
                    let written = &mut receipt.written_records;
                    let mut flush = |batch: &mut Vec<plybyte::Mutation>| -> NativeResult<()> {
                        if batch.is_empty() {
                            return Ok(());
                        }
                        cancel.check()?;
                        let count = batch.len();
                        let (snapshot, ids) = db.commit(
                            expected,
                            std::mem::replace(batch, Vec::with_capacity(MAX_RECORDS)),
                            cancel,
                        )?;
                        expected = snapshot;
                        *written += ids.len() as u64;
                        if ids.len() != count {
                            return Err(native("Native committed record count mismatch"));
                        }
                        progress(Progress {
                            phase: Phase::Writing,
                            total_records: None,
                            records: *written,
                        });
                        Ok(())
                    };
                    visit_accounted(&p.source, src, cancel, &mut receipt.source_coverage, |r| {
                        cancel.check()?;
                        let size = a.add_sized(&r)?;
                        if !batch.is_empty() && size > PAYLOAD_BUDGET.saturating_sub(bytes) {
                            flush(&mut batch)?;
                            bytes = 0;
                            cancel.check()?;
                        }
                        batch.push(plybyte::Mutation::InsertRecord(r));
                        bytes = bytes
                            .checked_add(size)
                            .ok_or_else(|| native("Batch payload byte count overflow"))?;
                        if batch.len() == MAX_RECORDS || bytes >= PAYLOAD_BUDGET {
                            flush(&mut batch)?;
                            bytes = 0;
                        }
                        Ok(())
                    })?;
                    flush(&mut batch)
                })();
                db.close();
                imported?;
            }
            Format::Pgn => {
                let file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&staged)?;
                let mut out = BufWriter::new(file);
                visit_accounted(
                    &p.source,
                    src,
                    cancel,
                    &mut receipt.source_coverage,
                    |mut r| {
                        project(&mut r, dst, p.policy, &mut receipt.losses, a.count + 1)?;
                        pgn::write_pgn(&r.game, &mut out, cancel)?;
                        a.add(&r)?;
                        receipt.written_records = a.count;
                        progress(Progress {
                            phase: Phase::Writing,
                            total_records: None,
                            records: a.count,
                        });
                        Ok(())
                    },
                )?;
                out.flush()?;
                out.get_ref().sync_all()?;
                drop(out);
            }
            _ => return Err(fail("Destination is read-only")),
        }
        validate_coverage(&receipt.source_coverage, p.policy)?;
        let mut b = Logical::new();
        progress(Progress {
            phase: Phase::Verifying,
            total_records: Some(a.count),
            records: 0,
        });
        visit(&staged, dst, cancel, |r| {
            b.add(&r)?;
            progress(Progress {
                phase: Phase::Verifying,
                total_records: Some(a.count),
                records: b.count,
            });
            Ok(())
        })?;
        let v = comparison(
            a,
            b,
            p.policy,
            receipt.losses.clone(),
            receipt.source_coverage.clone(),
        );
        let equal = v.equal;
        receipt.verification = Some(v);
        if !equal {
            return Err(fail(
                "Reopened staged destination differs from logical source",
            ));
        }
        progress(Progress {
            phase: Phase::Finalizing,
            total_records: None,
            records: receipt.written_records,
        });
        cancel.check()?;
        // Single-file native database and PGN. Hard-link publication is atomic
        // and never replaces an existing path; unsupported filesystems fail.
        if dst == Format::PlyByte {
            absent(&sidecar(&p.destination, "-lock"))?;
            absent(&sidecar(&p.destination, ".plybyte-owner"))?;
        }
        fs::hard_link(&staged, &p.destination)?;
        Ok(())
    })();
    if let Err(e) = staging.close() {
        receipt.staging_residue = Some(owned_path);
        receipt
            .warnings
            .push(format!("Owned staging cleanup failed: {e}"));
    }
    result
}
pub fn export_receipt(path: &Path, receipt: &Receipt) -> Result<()> {
    export_json_receipt(path, receipt)
}

/// Save the exact versioned read/export/write comparison report, including
/// invalid/unavailable lane evidence, to a fresh file.
pub fn export_benchmark_receipt(path: &Path, report: &BenchmarkReport) -> Result<()> {
    export_json_receipt(path, report)
}

/// Save the exact versioned query report, including configuration, independent
/// membership evidence and unranked failures, to a fresh file.
pub fn export_query_benchmark_receipt(path: &Path, report: &QueryBenchmarkReport) -> Result<()> {
    export_json_receipt(path, report)
}

/// Single no-clobber receipt publication path. Serialization, sync and
/// temporary-file failures cannot leave a partially written final receipt.
fn export_json_receipt(path: &Path, receipt: &impl Serialize) -> Result<()> {
    absent(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut out = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut out, receipt).map_err(|e| fail(e.to_string()))?;
    out.write_all(b"\n")?;
    out.as_file().sync_all()?;
    out.persist_noclobber(path)
        .map_err(|e| fail(e.error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod provenance_digest_tests {
    use super::*;
    use chessdb::{metadata::SourceProvenance, query::Snapshot};
    #[test]
    fn scid_handle_namespace_is_the_only_normalized_provenance_fact() {
        let cancel = Cancel::default();
        let mut game = None;
        pgn::read_pgn(b"1. e4 e5 *".as_slice(), &cancel, |g| {
            game = Some(g);
            Ok(())
        })
        .unwrap();
        let game = game.unwrap();
        let mut r = PlayableRecord {
            attributes: RecordAttributes::authored(&game).unwrap(),
            game,
        };
        let make = |namespace: &str,
                    schema: &str,
                    revision: u16,
                    id: u64,
                    bytes: &[u8],
                    origin: Option<Snapshot>| {
            let p = SourceProvenance::new(
                namespace.to_owned(),
                schema.to_owned(),
                revision,
                Some(GameId(id)),
                bytes,
            )
            .unwrap();
            if let Some(s) = origin {
                p.with_origin(s)
            } else {
                p
            }
        };
        let dig = |r: &PlayableRecord| {
            let mut h = Logical::new();
            h.add(r).unwrap();
            h.finish().1
        };
        let epoch = Snapshot {
            source: [1; 16],
            generation: 0,
        };
        let other = Snapshot {
            source: [2; 16],
            generation: 0,
        };
        let next = Snapshot {
            source: [2; 16],
            generation: 1,
        };
        let known = |id, bytes, origin| {
            Some(make(
                "forceply.scidvault",
                "si4-index",
                1,
                id,
                bytes,
                origin,
            ))
        };
        r.attributes.provenance = known(7, b"raw", Some(epoch));
        let a = dig(&r);
        r.attributes.provenance = known(7, b"raw", Some(other));
        assert_eq!(a, dig(&r));
        for p in [
            known(7, b"changed", Some(other)),
            known(8, b"raw", Some(other)),
            known(7, b"raw", None),
            known(7, b"raw", Some(next)),
            Some(make(
                "forceply.scidvault",
                "new-schema",
                1,
                7,
                b"raw",
                Some(other),
            )),
            Some(make(
                "forceply.scidvault",
                "si4-index",
                2,
                7,
                b"raw",
                Some(other),
            )),
        ] {
            r.attributes.provenance = p;
            assert_ne!(a, dig(&r));
        }
        r.attributes.provenance =
            Some(make("other.source", "si4-index", 1, 7, b"raw", Some(epoch)));
        let b = dig(&r);
        r.attributes.provenance =
            Some(make("other.source", "si4-index", 1, 7, b"raw", Some(other)));
        assert_ne!(b, dig(&r));
    }
}
