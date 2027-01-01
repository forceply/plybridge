use clap::{Parser, Subcommand, ValueEnum};
use plybridge_conversion::{self as core, Cancel, Format, Outcome, Policy, Progress};
use std::path::PathBuf;

#[derive(Clone, Copy, ValueEnum)]
enum FileFormat {
    Pgn,
    Plybyte,
    Cbh,
    TwoCbh,
    Cbv,
    Si3,
    Si4,
    Si5,
}
impl From<FileFormat> for Format {
    fn from(f: FileFormat) -> Self {
        match f {
            FileFormat::Pgn => Self::Pgn,
            FileFormat::Plybyte => Self::PlyByte,
            FileFormat::Cbh => Self::ChessBase,
            FileFormat::TwoCbh => Self::ChessBase2,
            FileFormat::Cbv => Self::ChessBaseArchive,
            FileFormat::Si3 => Self::Scid3,
            FileFormat::Si4 => Self::Scid4,
            FileFormat::Si5 => Self::Scid5,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum SuiteFormat {
    Pgn,
    Plybyte,
    Si4,
    Cbh,
    #[value(name = "2cbh")]
    TwoCbh,
}
impl From<SuiteFormat> for Format {
    fn from(value: SuiteFormat) -> Self {
        match value {
            SuiteFormat::Pgn => Self::Pgn,
            SuiteFormat::Plybyte => Self::PlyByte,
            SuiteFormat::Si4 => Self::Scid4,
            SuiteFormat::Cbh => Self::ChessBase,
            SuiteFormat::TwoCbh => Self::ChessBase2,
        }
    }
}
#[derive(Parser)]
#[command(
    version,
    about = "Local chess database conversion and logical verification"
)]
struct Args {
    /// Emit machine-readable JSON on stdout.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Show admitted native drivers and unavailable reference candidates.
    Drivers,
    /// Run equal-work full logical read trials with digest validation.
    Benchmark {
        source: PathBuf,
        #[arg(long, value_enum)]
        source_format: Option<FileFormat>,
        #[arg(long, default_value_t=3, value_parser=clap::value_parser!(u32).range(1..=9))]
        runs: u32,
        /// Trusted version-pinned scidpgn path: switch to independently verified SI3/SI4 PGN export comparison.
        #[arg(long, conflicts_with_all=["pgn_reference","cbtool_reference","brett_reference"])]
        scid_reference: Option<PathBuf>,
        /// Trusted installed PGN-extract executable: strict PGN re-export comparison.
        #[arg(long, conflicts_with_all=["scid_reference","cbtool_reference","brett_reference"])]
        pgn_reference: Option<PathBuf>,
        /// Trusted installed oschess CBTool executable: CBH/2CBH projected PGN export comparison.
        #[arg(long, conflicts_with_all=["scid_reference","pgn_reference","brett_reference"])]
        cbtool_reference: Option<PathBuf>,
        /// Trusted isolated MIT Brett format helper: verified export comparison.
        #[arg(long, conflicts_with_all=["scid_reference","pgn_reference","cbtool_reference"])]
        brett_reference: Option<PathBuf>,
        /// Save the complete versioned report to a new file, without overwrite.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Benchmark verified player, year, material, position and opening queries.
    QueryBenchmark {
        source: PathBuf,
        #[arg(long, value_enum)]
        source_format: Option<FileFormat>,
        /// Either colour; omit to choose the first previewed named player.
        #[arg(long)]
        player: Option<String>,
        #[arg(long, default_value_t = 2000)]
        since_year: u16,
        /// Exact standard-chess FEN. Default is the position after 1.e4.
        #[arg(long)]
        position_fen: Option<String>,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        page_size: u32,
        /// Maximum exact membership to verify before timing a workload.
        #[arg(long, default_value_t=100_000, value_parser=clap::value_parser!(u64).range(1..=10_000_000))]
        membership_limit: u64,
        #[arg(long, default_value_t=3, value_parser=clap::value_parser!(u32).range(1..=9))]
        runs: u32,
        /// Save the complete versioned report to a new file, without overwrite.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Compare the same verified authored PGN sample across database formats.
    BenchmarkFormats {
        source: PathBuf,
        /// A complete ordered sample of at most this many records (actual count is reported).
        #[arg(long, default_value_t = 100_000, value_parser = clap::value_parser!(u64).range(1..=10_000_000))]
        records: u64,
        /// Comma-separated native storage lanes. CBH/2CBH require the optional strict Brett writer.
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            default_value = "pgn,plybyte,si4"
        )]
        formats: Vec<SuiteFormat>,
        /// An existing folder for an owned disposable scratch workspace; defaults to system temp.
        #[arg(long)]
        scratch_dir: Option<PathBuf>,
        /// Explicit observed scratch-space budget, in MiB. Large runs require a suitable volume.
        #[arg(long, default_value_t = 2048, value_parser = clap::value_parser!(u64).range(128..=65_536))]
        scratch_mib: u64,
        /// Trusted optional isolated Brett format helper (classic CBH and generation 0x26 2CBH).
        #[arg(long)]
        brett_helper: Option<PathBuf>,
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=9))]
        runs: u32,
        /// One exact player applied to every representation; otherwise use the canonical sample's first named player.
        #[arg(long)]
        player: Option<String>,
        #[arg(long, default_value_t = 2000, value_parser = clap::value_parser!(u16).range(1..=9999))]
        since_year: u16,
        /// Exact standard-chess FEN shared by all format lanes.
        #[arg(long)]
        position_fen: Option<String>,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        page_size: u32,
        /// Maximum full membership verification; defaults to the requested sample ceiling.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=10_000_000))]
        membership_limit: Option<u64>,
        /// Save the complete versioned local report to a new file, without overwrite.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Verified fresh SI4 write comparison against a trusted installed tkscid.
    BenchmarkWrite {
        source: PathBuf,
        #[arg(long)]
        scid_writer_reference: PathBuf,
        #[arg(long, default_value_t=3, value_parser=clap::value_parser!(u32).range(1..=9))]
        runs: u32,
        /// Save the complete versioned report to a new file, without overwrite.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Inspect a source with a bounded preview.
    Inspect {
        source: PathBuf,
        #[arg(long, value_enum)]
        source_format: Option<FileFormat>,
        #[arg(long, default_value_t=20, value_parser=clap::value_parser!(u32).range(1..=200))]
        limit: u32,
    },
    /// Convert to a new destination; strict by default.
    Convert {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum)]
        source_format: Option<FileFormat>,
        #[arg(long, value_enum)]
        destination_format: Option<FileFormat>,
        /// Explicitly authorize removal of native entity IDs for PGN output.
        #[arg(long)]
        allow_entity_id_loss: bool,
        /// Permit documented native source projection, inactive slot omission and PGN attribute loss.
        #[arg(long, conflicts_with = "allow_entity_id_loss")]
        allow_native_projection: bool,
        /// Explicitly authorize a fresh SCID4 folder's portable projection of native-only fields/IDs.
        #[arg(long, conflicts_with_all=["allow_entity_id_loss","allow_native_projection"])]
        allow_scid4_projection: bool,
        /// Select an independently installed trusted CBTool executable (CBH/2CBH to PGN with native projection consent only).
        #[arg(long, requires = "allow_native_projection")]
        cbtool: Option<PathBuf>,
        /// Save a versioned receipt to a new file.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Explicit isolated Brett writer: strict portable PGN to a new verified family folder.
    BrettWrite {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum)]
        destination_format: FileFormat,
        /// Trusted installed Brett format helper executable. Native defaults are unchanged.
        #[arg(long)]
        brett_writer: PathBuf,
        /// Save a versioned writer receipt to a new file.
        #[arg(long)]
        receipt: Option<PathBuf>,
    },
    /// Independently verify a previously published strict Brett output folder.
    VerifyBrettWrite {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum)]
        destination_format: FileFormat,
    },
    /// Compare two sources by canonical logical content and record order.
    Verify {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum)]
        source_format: Option<FileFormat>,
        #[arg(long, value_enum)]
        destination_format: Option<FileFormat>,
        #[arg(long)]
        allow_entity_id_loss: bool,
        /// Permit documented native source projection, inactive slot omission and PGN attribute loss.
        #[arg(long, conflicts_with = "allow_entity_id_loss")]
        allow_native_projection: bool,
        /// Explicitly authorize a fresh SCID4 folder's portable projection of native-only fields/IDs.
        #[arg(long, conflicts_with_all=["allow_entity_id_loss","allow_native_projection"])]
        allow_scid4_projection: bool,
    },
}
fn format(path: &std::path::Path, hint: Option<FileFormat>) -> core::Result<Format> {
    hint.map(Into::into).map_or_else(|| core::detect(path), Ok)
}
fn output_format(path: &std::path::Path, hint: Option<FileFormat>) -> core::Result<Format> {
    hint.map(Into::into)
        .map_or_else(|| core::destination_format(path), Ok)
}
fn policy(allow: bool, projection: bool, scid4: bool) -> Policy {
    if scid4 {
        Policy::Scid4PortableProjection
    } else if projection {
        Policy::NativeProjection
    } else if allow {
        Policy::DropEntityIds
    } else {
        Policy::Strict
    }
}
fn suite_format_name(format: Format) -> &'static str {
    match format {
        Format::Pgn => "PGN",
        Format::PlyByte => "PlyByte",
        Format::Scid4 => "SCID4",
        Format::ChessBase => "ChessBase CBH",
        Format::ChessBase2 => "ChessBase 2CBH",
        Format::ChessBaseArchive => "ChessBase archive",
        Format::Scid3 => "SCID3",
        Format::Scid5 => "SCID5",
    }
}
fn suite_bytes(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || "unavailable".into(),
        |n| format!("{:.2} MiB ({n} bytes)", n as f64 / (1 << 20) as f64),
    )
}
fn suite_seconds(seconds: Option<f64>) -> String {
    seconds.map_or_else(|| "unavailable".into(), |s| format!("{s:.6} s"))
}
fn print_format_suite(report: &core::FormatSuiteReport) {
    println!(
        "Same-corpus format comparison: {} actual games (requested maximum {}), source unchanged: {}",
        report.selected_records, report.requested_records, report.source_unchanged
    );
    println!(
        "{}",
        if report.source_exhausted {
            "Selected all available games."
        } else {
            "Selected the requested complete prefix; unselected suffix not qualified."
        }
    );
    println!(
        "Canonical ordered logical SHA256: {} ({})",
        report.canonical_sha256, report.canonical_digest_schema
    );
    println!(
        "Canonical sample: {}, prepared in {:.3} s; scratch budget {}, free-space reserve {}",
        suite_bytes(Some(report.canonical_bytes)),
        report.canonicalization_seconds,
        suite_bytes(Some(report.scratch_budget_bytes)),
        suite_bytes(Some(report.scratch_reserve_bytes))
    );
    println!("Owned scratch cleaned: {}", report.scratch_cleaned);
    if let Some(warning) = &report.scratch_cleanup_warning {
        eprintln!("Scratch cleanup warning: {warning}");
    }
    let comparable: Vec<_> = report
        .lanes
        .iter()
        .filter(|lane| {
            lane.status == core::BenchmarkStatus::Valid
                && lane.read_status == core::BenchmarkStatus::Valid
                && lane.logical_sha256.as_deref() == Some(report.canonical_sha256.as_str())
        })
        .filter_map(|lane| lane.read_median_seconds)
        .filter(|s| s.is_finite() && *s > 0.)
        .collect();
    let best = if report.source_unchanged && report.scratch_cleaned && comparable.len() >= 2 {
        comparable.into_iter().reduce(f64::min)
    } else {
        None
    };
    for lane in &report.lanes {
        println!(
            "\n{} ({}) — {:?}",
            suite_format_name(lane.format),
            lane.driver,
            lane.status
        );
        if let Some(reason) = &lane.reason {
            println!("  {reason}");
        }
        println!(
            "  Storage family: {}; auxiliary storage: {}",
            suite_bytes(lane.storage_bytes),
            suite_bytes(lane.storage_auxiliary_bytes)
        );
        println!("  Verified build: {}", suite_seconds(lane.build_seconds));
        println!("  Builder: {}", lane.build_driver);
        if let Some(hash) = &lane.builder_executable_sha256 {
            println!("  Independent helper SHA-256: {hash}");
        }

        if let Some(query) = &lane.query_report {
            println!(
                "  Query preparation: {}; {}",
                suite_seconds(query.preparation_seconds),
                query.preparation
            );
        }
        println!(
            "  Full portable read: {:?}; {}",
            lane.read_status,
            suite_seconds(lane.read_median_seconds)
        );
        if report.source_unchanged
            && report.scratch_cleaned
            && lane.read_status == core::BenchmarkStatus::Valid
            && lane.logical_sha256.as_deref() == Some(report.canonical_sha256.as_str())
            && let Some(seconds) = lane.read_median_seconds
            && seconds.is_finite()
            && seconds > 0.
        {
            println!(
                "    {:.0} games/s",
                report.selected_records as f64 / seconds
            );
        }
        if let (Some(best), Some(seconds)) = (best, lane.read_median_seconds)
            && lane.status == core::BenchmarkStatus::Valid
            && lane.read_status == core::BenchmarkStatus::Valid
            && lane.logical_sha256.as_deref() == Some(report.canonical_sha256.as_str())
            && seconds.is_finite()
            && seconds > 0.
        {
            if (seconds - best).abs() <= f64::EPSILON {
                println!("    Lowest measured median among admitted equal-work read lanes");
            } else {
                println!(
                    "    {:.2}× the lowest verified full-read elapsed time",
                    seconds / best
                );
            }
        }
        if let Some(reason) = &lane.read_reason {
            println!("    {reason}");
        }
        println!("  Query medians (independent warm measurements; not paired rankings):");
        for case in &lane.query_cases {
            println!(
                "    {}: {:?}, count/statistics {}, first page {}",
                case.operation,
                case.status,
                suite_seconds(case.median_count_or_statistics_seconds),
                suite_seconds(case.median_first_page_seconds)
            );
            if let Some(reason) = &case.reason {
                println!("      {reason}");
            }
        }
    }
    println!("\n{}", report.methodology);
}
fn run(args: Args, cancel: &Cancel) -> core::Result<i32> {
    match args.command {
        Command::Drivers => {
            let registry = core::driver_registry();
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&registry).expect("registry")
                );
            } else {
                for d in registry {
                    println!("{}: {} — {}", d.id, d.status, d.scope);
                }
            }
            Ok(0)
        }
        Command::Benchmark {
            source,
            source_format,
            runs,
            scid_reference,
            pgn_reference,
            cbtool_reference,
            brett_reference,
            receipt,
        } => {
            let selected = format(&source, source_format)?;
            let progress = |p: core::Progress| {
                if p.records.is_multiple_of(4096) {
                    eprintln!("{:?}: {} records", p.phase, p.records);
                }
            };
            let reference = scid_reference
                .map(|p| (core::ReferenceBackend::OfficialScid, p))
                .or_else(|| pgn_reference.map(|p| (core::ReferenceBackend::PgnExtract, p)))
                .or_else(|| cbtool_reference.map(|p| (core::ReferenceBackend::OsChessCbTool, p)))
                .or_else(|| brett_reference.map(|p| (core::ReferenceBackend::Brett, p)));
            let report = if let Some((backend, exe)) = reference {
                core::benchmark_export(
                    &source,
                    selected,
                    backend,
                    &exe,
                    runs as usize,
                    cancel,
                    progress,
                )?
            } else {
                core::benchmark_read(&source, selected, runs as usize, cancel, progress)?
            };
            if let Some(path) = receipt {
                core::export_benchmark_receipt(&path, &report)?;
            }
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("benchmark report")
                );
            } else {
                for lane in &report.lanes {
                    println!(
                        "{}: {:?}; median {:?} s, {:?} records/s; {}",
                        lane.driver,
                        lane.status,
                        lane.median_seconds,
                        lane.records_per_second,
                        lane.reason.as_deref().unwrap_or("verified equal work")
                    );
                }
            }
            Ok(
                if report
                    .lanes
                    .iter()
                    .any(|l| l.status == core::BenchmarkStatus::Invalid)
                {
                    2
                } else {
                    0
                },
            )
        }
        Command::QueryBenchmark {
            source,
            source_format,
            player,
            since_year,
            position_fen,
            page_size,
            membership_limit,
            runs,
            receipt,
        } => {
            let mut config = core::QueryBenchmarkConfig {
                player,
                since_year,
                page_size: page_size as usize,
                membership_limit,
                runs: runs as usize,
                ..Default::default()
            };
            if let Some(fen) = position_fen {
                config.position_fen = fen;
            }
            let report = core::benchmark_queries(
                &source,
                format(&source, source_format)?,
                config,
                cancel,
                |p| {
                    if p.records.is_multiple_of(4096) {
                        eprintln!("{:?}: {} records", p.phase, p.records);
                    }
                },
            )?;
            if let Some(path) = receipt {
                core::export_query_benchmark_receipt(&path, &report)?;
            }
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("query benchmark report")
                );
            } else {
                println!(
                    "{} prepared: {:?} s; streamed oracle {:.3} s",
                    report.driver.id, report.preparation_seconds, report.oracle_seconds
                );
                for c in &report.cases {
                    println!(
                        "{}: {:?}; count {:?}; count/statistics {:?} s, first page {:?} s; {}",
                        c.operation,
                        c.status,
                        c.observed_count,
                        c.median_count_or_statistics_seconds,
                        c.median_first_page_seconds,
                        c.reason.as_deref().unwrap_or("verified membership")
                    );
                }
            }
            Ok(
                if report
                    .cases
                    .iter()
                    .any(|c| c.status == core::BenchmarkStatus::Invalid)
                {
                    2
                } else {
                    0
                },
            )
        }
        Command::BenchmarkFormats {
            source,
            records,
            formats,
            scratch_dir,
            scratch_mib,
            brett_helper,
            runs,
            player,
            since_year,
            position_fen,
            page_size,
            membership_limit,
            receipt,
        } => {
            let mut query = core::QueryBenchmarkConfig {
                player,
                since_year,
                page_size: page_size as usize,
                membership_limit: membership_limit.unwrap_or(records),
                runs: runs as usize,
                ..Default::default()
            };
            if let Some(fen) = position_fen {
                query.position_fen = fen;
            }
            let config = core::FormatSuiteConfig {
                record_limit: records,
                runs: runs as usize,
                scratch_parent: scratch_dir.unwrap_or_else(std::env::temp_dir),
                scratch_budget_bytes: scratch_mib * (1 << 20),
                formats: formats.into_iter().map(Into::into).collect(),
                brett_helper,
                query,
            };
            let report = core::benchmark_formats(&source, config, cancel, |p| {
                if p.records.is_multiple_of(4096) {
                    eprintln!("{:?}: {} records", p.phase, p.records);
                }
            })?;
            if let Some(path) = receipt {
                core::export_format_suite_receipt(&path, &report)?;
            }
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("format suite report")
                );
            } else {
                print_format_suite(&report);
            }
            // A comparison needs at least two actually equivalent read lanes.
            // An unsupported optional writer alone is not an overall failure.
            let comparable = report
                .lanes
                .iter()
                .filter(|lane| {
                    lane.status == core::BenchmarkStatus::Valid
                        && lane.read_status == core::BenchmarkStatus::Valid
                        && lane.logical_sha256.as_deref() == Some(report.canonical_sha256.as_str())
                        && lane.read_median_seconds.is_some()
                })
                .count();
            let invalid = report.lanes.iter().any(|lane| {
                lane.status == core::BenchmarkStatus::Invalid
                    || lane.read_status == core::BenchmarkStatus::Invalid
                    || lane
                        .query_cases
                        .iter()
                        .any(|case| case.status == core::BenchmarkStatus::Invalid)
            });
            Ok(
                if invalid || comparable < 2 || !report.source_unchanged || !report.scratch_cleaned
                {
                    2
                } else {
                    0
                },
            )
        }
        Command::BenchmarkWrite {
            source,
            scid_writer_reference,
            runs,
            receipt,
        } => {
            let report = core::benchmark_si4_write(
                &source,
                &scid_writer_reference,
                runs as usize,
                cancel,
                |p| {
                    if p.records.is_multiple_of(4096) {
                        eprintln!("{:?}: {} records", p.phase, p.records);
                    }
                },
            )?;
            if let Some(path) = receipt {
                core::export_benchmark_receipt(&path, &report)?;
            }
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("benchmark report")
                );
            } else {
                println!("{}", report.operation);
                for lane in &report.lanes {
                    println!(
                        "{}: {:?}; median {:?} s, {:?} records/s; {}",
                        lane.driver,
                        lane.status,
                        lane.median_seconds,
                        lane.records_per_second,
                        lane.reason.as_deref().unwrap_or("verified equal work")
                    );
                }
            }
            Ok(
                if report
                    .lanes
                    .iter()
                    .any(|l| l.status == core::BenchmarkStatus::Invalid)
                {
                    2
                } else {
                    0
                },
            )
        }
        Command::Inspect {
            source,
            source_format,
            limit,
        } => {
            let result = core::inspect(
                &source,
                format(&source, source_format)?,
                limit as usize,
                cancel,
            )?;
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&result).expect("serialize inspection")
                );
            } else {
                println!(
                    "Driver: {} {}\nRecords: {}\nPreview:",
                    result.driver.id,
                    result.driver.version,
                    result
                        .record_count
                        .map_or("not counted".into(), |n| n.to_string())
                );
                println!("Capabilities: {:?}", result.driver.capabilities);
                for row in result.preview {
                    println!(
                        "{}  {} – {}  {}  {} plies",
                        row.ordinal,
                        row.white.as_deref().unwrap_or("?"),
                        row.black.as_deref().unwrap_or("?"),
                        row.result,
                        row.plies
                    );
                }
                for warning in result.warnings {
                    println!("Warning: {warning}");
                }
                for limit in result.driver.limitations {
                    println!("Limitation: {limit}");
                }
            }
            Ok(0)
        }
        Command::Convert {
            source,
            destination,
            source_format,
            destination_format,
            allow_entity_id_loss,
            allow_native_projection,
            allow_scid4_projection,
            cbtool,
            receipt,
        } => {
            let plan = core::plan(
                &source,
                format(&source, source_format)?,
                &destination,
                output_format(&destination, destination_format)?,
                policy(
                    allow_entity_id_loss,
                    allow_native_projection,
                    allow_scid4_projection,
                ),
            )?;
            let mut last = None;
            let progress = |p: Progress| {
                if p.records.is_multiple_of(256) || last != Some(std::mem::discriminant(&p.phase)) {
                    eprintln!("{:?}: {} records", p.phase, p.records);
                }
                last = Some(std::mem::discriminant(&p.phase));
            };
            let result = if let Some(executable) = cbtool {
                core::execute_cbtool(plan, &executable, cancel, progress)
            } else {
                core::execute(plan, cancel, progress)
            };
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&result).expect("serialize receipt")
                );
            } else {
                println!(
                    "{:?}: {} records; {} lost fields; verified: {}",
                    result.outcome,
                    result.written_records,
                    result.losses.fields,
                    result.verification.as_ref().is_some_and(|v| v.equal)
                );
                for message in result.errors.iter().chain(&result.warnings) {
                    eprintln!("{message}");
                }
            }
            if let Some(path) = receipt {
                core::export_receipt(&path, &result)?;
            }
            Ok(match result.outcome {
                Outcome::Completed => 0,
                Outcome::Failed => 1,
                Outcome::Cancelled => 130,
            })
        }
        Command::BrettWrite {
            source,
            destination,
            destination_format,
            brett_writer,
            receipt,
        } => {
            let plan = core::plan_brett_write(
                &source,
                &destination,
                destination_format.into(),
                &brett_writer,
            )?;
            let result = core::execute_brett_write(plan, cancel, |p| {
                eprintln!("{:?}: {} records", p.phase, p.records);
            });
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&result).expect("Brett writer receipt")
                );
            } else {
                println!(
                    "{:?}; exact portable verification: {}",
                    result.outcome,
                    result
                        .verification
                        .as_ref()
                        .is_some_and(|v| v.logical.equal)
                );
                for message in result.errors.iter().chain(&result.warnings) {
                    eprintln!("{message}");
                }
                if let Some(v) = &result.verification {
                    println!(
                        "{} games, {} bytes; target normalization fields {}; target metadata coverage limitations {}",
                        v.logical.destination_records,
                        v.family_bytes,
                        v.target_normalizations.fields,
                        v.target_coverage.metadata_incomplete_records
                    );
                }
            }
            if let Some(path) = receipt {
                core::export_brett_receipt(&path, &result)?;
            }
            Ok(match result.outcome {
                Outcome::Completed => 0,
                Outcome::Failed => 1,
                Outcome::Cancelled => 130,
            })
        }
        Command::VerifyBrettWrite {
            source,
            destination,
            destination_format,
        } => {
            let v =
                core::verify_brett_write(&source, &destination, destination_format.into(), cancel)?;
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&v).expect("Brett family verification")
                );
            } else {
                println!(
                    "Exact portable equality: {}; {} source games, {} destination games; target normalization fields {}; target metadata coverage limitations {}",
                    v.logical.equal,
                    v.logical.source_records,
                    v.logical.destination_records,
                    v.target_normalizations.fields,
                    v.target_coverage.metadata_incomplete_records
                );
            }
            Ok(if v.logical.equal { 0 } else { 2 })
        }
        Command::Verify {
            source,
            destination,
            source_format,
            destination_format,
            allow_entity_id_loss,
            allow_native_projection,
            allow_scid4_projection,
        } => {
            let target = if destination_format.is_none()
                && destination.is_dir()
                && destination.join("database.si4").is_file()
            {
                Format::Scid4
            } else {
                format(&destination, destination_format)?
            };
            let result = core::verify(
                &source,
                format(&source, source_format)?,
                &destination,
                target,
                policy(
                    allow_entity_id_loss,
                    allow_native_projection,
                    allow_scid4_projection,
                ),
                cancel,
            )?;
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&result).expect("serialize verification")
                );
            } else {
                println!(
                    "Logical equality: {}; source records: {}; destination records: {}",
                    result.equal, result.source_records, result.destination_records
                );
            }
            Ok(if result.equal { 0 } else { 2 })
        }
    }
}
fn main() {
    let args = Args::parse();
    let machine = args.json;
    let cancel = Cancel::default();
    let signal = cancel.clone();
    if let Err(e) = ctrlc::set_handler(move || signal.cancel()) {
        eprintln!("Cannot install cancellation handler: {e}");
        std::process::exit(1);
    }
    let result = std::thread::Builder::new()
        .name("plybridge-native".into())
        .stack_size(core::WORKER_STACK_BYTES)
        .spawn(move || run(args, &cancel))
        .map_err(|e| core::Failure {
            message: format!("Cannot start native worker: {e}"),
            cancelled: false,
        })
        .and_then(|worker| {
            worker.join().map_err(|_| core::Failure {
                message: "Native worker panicked".into(),
                cancelled: false,
            })
        })
        .and_then(|result| result);
    let code = match result {
        Ok(code) => code,
        Err(e) => {
            if machine {
                println!("{}", serde_json::to_string(&e).expect("serialize error"));
            } else {
                eprintln!("{e}");
            }
            if e.cancelled { 130 } else { 1 }
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod format_suite_cli_tests {
    use super::*;

    #[test]
    fn comparison_defaults_are_bounded_native_lanes() {
        let args = Args::try_parse_from(["plybridge", "benchmark-formats", "source.pgn"]).unwrap();
        match args.command {
            Command::BenchmarkFormats {
                records,
                formats,
                scratch_mib,
                runs,
                membership_limit,
                ..
            } => {
                assert_eq!(records, 100_000);
                assert_eq!(scratch_mib, 2048);
                assert_eq!(runs, 3);
                assert!(membership_limit.is_none());
                assert_eq!(
                    formats.into_iter().map(Format::from).collect::<Vec<_>>(),
                    vec![Format::Pgn, Format::PlyByte, Format::Scid4]
                );
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn explicit_formats_and_scale_require_valid_scope() {
        let args = Args::try_parse_from([
            "plybridge",
            "benchmark-formats",
            "source.pgn",
            "--formats",
            "pgn,plybyte,cbh,2cbh",
            "--records",
            "10000000",
            "--scratch-mib",
            "65536",
            "--runs",
            "1",
            "--brett-helper",
            "helper",
        ])
        .unwrap();
        match args.command {
            Command::BenchmarkFormats {
                records,
                formats,
                scratch_mib,
                runs,
                brett_helper,
                ..
            } => {
                assert_eq!(records, 10_000_000);
                assert_eq!(scratch_mib, 65_536);
                assert_eq!(runs, 1);
                assert_eq!(brett_helper, Some("helper".into()));
                assert_eq!(
                    formats.into_iter().map(Format::from).collect::<Vec<_>>(),
                    vec![
                        Format::Pgn,
                        Format::PlyByte,
                        Format::ChessBase,
                        Format::ChessBase2
                    ]
                );
            }
            _ => panic!("wrong command"),
        }
        for (flag, invalid) in [
            ("--records", "0"),
            ("--records", "10000001"),
            ("--scratch-mib", "65537"),
            ("--runs", "10"),
            ("--formats", "si5"),
        ] {
            assert!(
                Args::try_parse_from([
                    "plybridge",
                    "benchmark-formats",
                    "source.pgn",
                    flag,
                    invalid
                ])
                .is_err()
            );
        }
    }
}
