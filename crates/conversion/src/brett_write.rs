//! Explicit trusted external Brett writer admission. No native source projection
//! and no overwrite: only a fully verified regular, fresh family is published.
use crate::{
    Cancel, Failure, Format, Logical, Losses, NativeError, Outcome, Phase, Policy, Progress,
    Result, SourceCoverage, Verification, absent, comparison, fail, project, si4_output,
    validate_coverage, visit_accounted,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_SOURCE: u64 = 1 << 30;
const MAX_OUTPUT: u64 = 2 << 30;
const MAX_FILES: usize = 128;
const MAX_WALL: Duration = Duration::from_secs(600);
const MAX_STDERR: u64 = 1 << 20;
const DIGEST_SCHEMA: &str = "plybridge-brett-portable-v1-sha256";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrettWritePlan {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub destination_format: Format,
    pub helper: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrettWriteVerification {
    pub logical: Verification,
    pub target_coverage: SourceCoverage,
    /// Target-native generated facts removed solely from comparison. This is
    /// NOT a source loss consent or a count of authored PGN facts omitted.
    pub target_normalizations: Losses,
    pub family_bytes: u64,
    pub family_members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrettWriteReceipt {
    pub schema_version: u32,
    pub plan: BrettWritePlan,
    pub outcome: Outcome,
    pub executable_sha256: Option<String>,
    pub source_sha256: Option<String>,
    pub source_bytes: u64,
    pub verification: Option<BrettWriteVerification>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub staging_residue: Option<PathBuf>,
    pub elapsed_ms: u64,
}

fn members(format: Format) -> Result<&'static [&'static str]> {
    match format {
        Format::ChessBase => Ok(&[
            "database.cbh",
            "database.cbg",
            "database.cba",
            "database.cbc",
            "database.cbp",
            "database.cbs",
            "database.cbt",
        ]),
        Format::ChessBase2 => Ok(&[
            "database.2cbh",
            "database.2cbg",
            "database.2cba",
            "database.2lid",
        ]),
        Format::Scid4 => Ok(&["database.si4", "database.sg4", "database.sn4"]),
        _ => Err(fail(
            "Brett writer supports only fresh CBH, generation 0x26 2CBH, or SI4 folders",
        )),
    }
}

fn regular(m: &Metadata, directory: bool) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if directory {
        m.file_type().is_dir()
    } else {
        m.file_type().is_file()
    }
}

/// The user explicitly chooses a trusted executable. It is not a sandbox:
/// this is a separate child with a disposable input, bounded output monitoring,
/// mandatory independent readback, and a no-replace publication point.
pub fn plan_brett_write(
    source: &Path,
    destination: &Path,
    format: Format,
    helper: &Path,
) -> Result<BrettWritePlan> {
    members(format)?;
    if !si4_output::available() {
        return Err(fail(
            "Atomic no-replace directory publication is unavailable",
        ));
    }
    let source = source.canonicalize()?;
    let m = source.metadata()?;
    if !m.is_file() || m.len() > MAX_SOURCE || crate::detect(&source)? != Format::Pgn {
        return Err(fail(
            "Brett writer requires regular portable PGN (maximum 1 GiB)",
        ));
    }
    let helper = helper.canonicalize()?;
    if !helper.metadata()?.is_file() {
        return Err(fail(
            "Select a trusted installed Brett format helper executable",
        ));
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let name = destination
        .file_name()
        .ok_or_else(|| fail("New output folder name required"))?;
    let destination = parent.join(name);
    if destination
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|e| {
            ["cbh", "2cbh", "si4"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
    {
        return Err(fail(
            "Destination is a new folder, not an individual index file",
        ));
    }
    absent(&destination)?;
    Ok(BrettWritePlan {
        source,
        destination,
        destination_format: format,
        helper,
    })
}

fn stream_hash(
    path: &Path,
    max: u64,
    copy: Option<&Path>,
    cancel: &Cancel,
) -> Result<(u64, String)> {
    let mut input = BufReader::new(File::open(path)?);
    let mut output = copy
        .map(|p| OpenOptions::new().create_new(true).write(true).open(p))
        .transpose()?;
    let mut sha = Sha256::new();
    let mut n = 0u64;
    let mut buf = [0u8; 65536];
    loop {
        cancel.check()?;
        let got = input.read(&mut buf)?;
        if got == 0 {
            break;
        }
        n = n
            .checked_add(got as u64)
            .ok_or_else(|| fail("File size overflow"))?;
        if n > max {
            return Err(fail("Brett input or helper exceeds 1 GiB bound"));
        }
        sha.update(&buf[..got]);
        if let Some(w) = &mut output {
            w.write_all(&buf[..got])?;
        }
    }
    if let Some(w) = output {
        w.sync_all()?;
    }
    Ok((n, format!("{:x}", sha.finalize())))
}

fn strict_source(path: &Path, cancel: &Cancel) -> Result<(Logical, SourceCoverage)> {
    let metadata = path.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_SOURCE {
        return Err(fail(
            "Brett verification requires regular PGN (maximum 1 GiB)",
        ));
    }
    let mut digest = Logical::new();
    let mut coverage = SourceCoverage::default();
    visit_accounted(path, Format::Pgn, cancel, &mut coverage, |r| {
        let authored = crate::RecordAttributes::authored(&r.game)?;
        let h = &r.game.header;
        if r.attributes != authored
            || [&h.white, &h.black, &h.event, &h.site]
                .iter()
                .any(|e| e.id.is_some())
        {
            return Err(NativeError::Unsupported(
                "Brett strict writer requires ordinary authored portable facts without local entity IDs",
            ));
        }
        digest.add(&r)
    })?;
    validate_coverage(&coverage, Policy::Strict)?;
    if coverage.analysis != 0 || coverage.games != digest.count {
        return Err(fail("Source must be ordinary authored portable games"));
    }
    Ok((digest, coverage))
}

fn exact_family(folder: &Path, format: Format) -> Result<(PathBuf, u64, Vec<String>)> {
    if !regular(&folder.symlink_metadata()?, true) {
        return Err(fail("Output is not a regular family directory"));
    }
    let expected = members(format)?;
    let mut seen = Vec::new();
    let mut bytes = 0u64;
    for entry in fs::read_dir(folder)? {
        let e = entry?;
        let meta = e.path().symlink_metadata()?;
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| fail("Invalid output member name"))?;
        if !expected.contains(&name.as_str()) || !regular(&meta, false) {
            return Err(fail(
                "Unexpected or non-regular output family member (sidecars not admitted)",
            ));
        }
        bytes = bytes
            .checked_add(meta.len())
            .ok_or_else(|| fail("Output size overflow"))?;
        if bytes > MAX_OUTPUT {
            return Err(fail("Brett family exceeds 2 GiB bound"));
        }
        seen.push(name);
    }
    seen.sort_unstable();
    if seen.len() != expected.len() {
        return Err(fail("Incomplete output family"));
    }
    let header = folder.join(expected[0]);
    if format == Format::ChessBase2 {
        let mut prefix = [0u8; 12];
        File::open(&header)?.read_exact(&mut prefix)?;
        if prefix[8] != 0x26 {
            return Err(fail(
                "Brett 2CBH output generation is not the admitted 0x26",
            ));
        }
    }
    Ok((header, bytes, seen))
}

fn target_coverage_ok(c: &SourceCoverage, format: Format, count: u64) -> bool {
    c.slots == count
        && c.games == count
        && c.analysis == 0
        && c.deleted == 0
        && c.nonplayable == 0
        && c.omitted_annotation_items == 0
        && c.unresolved_attachments == 0
        && c.language_labels_omitted == 0
        && c.decoding_fallback == 0
        && c.unspecified_coverage_records == 0
        && c.unsupported_annotation_codes.is_empty()
        && c.archive_members == 0
        && c.archive_asset_members == 0
        && (format == Format::ChessBase || (c.relocated_text == 0 && c.symbol_roles_omitted == 0))
        && (matches!(format, Format::ChessBase | Format::ChessBase2)
            || c.metadata_incomplete_records == 0)
}

struct ReadFamily {
    logical: Logical,
    target_coverage: SourceCoverage,
    target_normalizations: Losses,
    family_bytes: u64,
    family_members: Vec<String>,
}
fn read_family(folder: &Path, format: Format, cancel: &Cancel) -> Result<ReadFamily> {
    let (header, family_bytes, family_members) = exact_family(folder, format)?;
    let mut b = Logical::new();
    let mut target_coverage = SourceCoverage::default();
    let mut target_normalizations = Losses::default();
    visit_accounted(&header, format, cancel, &mut target_coverage, |mut r| {
        if r.attributes.kind != chessdb::record::records::RecordKind::Game {
            return Err(NativeError::Corrupt(
                "Brett target is not an ordinary game".into(),
            ));
        }
        project(
            &mut r,
            Format::Pgn,
            Policy::NativeProjection,
            &mut target_normalizations,
            b.count + 1,
        )?;
        b.add(&r)
    })?;
    // Only known generated-native fields from admitted independent readbacks.
    // Any authored Game difference remains visible in the exact digest.
    if target_normalizations
        .native_attribute_fields
        .keys()
        .any(|f| {
            ![
                "additional",
                "names",
                "provenance",
                "round",
                "time_controls",
            ]
            .contains(&f.as_str())
        })
    {
        return Err(fail(format!(
            "Unadmitted target-generated metadata normalization: {:?}",
            target_normalizations.native_attribute_fields
        )));
    }
    if !target_coverage_ok(&target_coverage, format, b.count) {
        return Err(fail(format!(
            "Target has unadmitted coverage: omitted annotations {}, unresolved attachments {}, nonplayable {}, deleted {}, decoding fallback {}, language omissions {}, unknown annotation codes {:?}; details {:?}",
            target_coverage.omitted_annotation_items,
            target_coverage.unresolved_attachments,
            target_coverage.nonplayable,
            target_coverage.deleted,
            target_coverage.decoding_fallback,
            target_coverage.language_labels_omitted,
            target_coverage.unsupported_annotation_codes,
            target_coverage
        )));
    }
    Ok(ReadFamily {
        logical: b,
        target_coverage,
        target_normalizations,
        family_bytes,
        family_members,
    })
}

/// Reuse the exact admitted writer readback normalization, without rereading
/// the canonical source inside a full-read benchmark trial.
pub(crate) fn target_family_digest(
    folder: &Path,
    format: Format,
    cancel: &Cancel,
) -> Result<Logical> {
    Ok(read_family(folder, format, cancel)?.logical)
}

fn compare_family(
    a: Logical,
    coverage: SourceCoverage,
    folder: &Path,
    format: Format,
    cancel: &Cancel,
) -> Result<BrettWriteVerification> {
    let target = read_family(folder, format, cancel)?;
    let mut logical = comparison(
        a,
        target.logical,
        Policy::Strict,
        Losses::default(),
        coverage,
    );
    logical.digest_schema = DIGEST_SCHEMA.into();
    Ok(BrettWriteVerification {
        logical,
        target_coverage: target.target_coverage,
        target_normalizations: target.target_normalizations,
        family_bytes: target.family_bytes,
        family_members: target.family_members,
    })
}

/// Independently reopen the entire selected exact family; target folder format
/// must be supplied explicitly. No writer or helper is needed to verify it.
pub fn verify_brett_write(
    source: &Path,
    destination: &Path,
    format: Format,
    cancel: &Cancel,
) -> Result<BrettWriteVerification> {
    let (digest, coverage) = strict_source(source, cancel)?;
    compare_family(digest, coverage, destination, format, cancel)
}

struct RunningChild(Option<Child>);
impl Drop for RunningChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// An independently executing writer may atomically rename an enumerated
/// temporary companion before the polling thread reads its metadata. Only a
/// vanished, already enumerated leaf in a live-child observation is absent;
/// all other errors (and every final scan) remain strict.
fn monitored_leaf(path: &Path, child_running: bool) -> Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if child_running && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn monitor_dir(path: &Path, child_running: bool) -> Result<u64> {
    if !regular(&path.symlink_metadata()?, true) {
        return Err(fail("Writer stage directory changed"));
    }
    let mut bytes = 0u64;
    for (i, e) in fs::read_dir(path)?.enumerate() {
        if i >= MAX_FILES {
            return Err(fail("Writer created too many stage files"));
        }
        let leaf = e?.path();
        let Some(meta) = monitored_leaf(&leaf, child_running)? else {
            continue;
        };
        if !regular(&meta, false) {
            return Err(fail("Writer created a non-regular stage entry"));
        }
        bytes = bytes
            .checked_add(meta.len())
            .ok_or_else(|| fail("Stage byte overflow"))?;
        if bytes > MAX_OUTPUT {
            return Err(fail("Writer exceeds 2 GiB output bound"));
        }
    }
    Ok(bytes)
}

fn run_writer(
    helper: &Path,
    input: &Path,
    output: &Path,
    format: Format,
    scratch: &Path,
    log: &Path,
    cancel: &Cancel,
) -> Result<()> {
    cancel.check()?;
    let log_file = OpenOptions::new().write(true).create_new(true).open(log)?;
    let mut command = Command::new(helper);
    command
        .arg("write")
        .arg(input)
        .arg(output.join(members(format)?[0]))
        .current_dir(output)
        .env("TMPDIR", scratch)
        .env("TEMP", scratch)
        .env("TMP", scratch)
        .env("PLYBRIDGE_BRETT_CACHE", scratch)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_file));
    let mut running =
        RunningChild(Some(command.spawn().map_err(|e| {
            fail(format!("Cannot start standalone Brett writer: {e}"))
        })?));
    let start = Instant::now();
    loop {
        cancel.check()?;
        if start.elapsed() > MAX_WALL {
            return Err(fail("Brett writer exceeded 10-minute bound"));
        }
        if let Some(status) = running.0.as_mut().expect("child live").try_wait()? {
            running.0.take();
            if !status.success() {
                let mut message = String::new();
                let mut bounded = Vec::new();
                File::open(log)?.take(4096).read_to_end(&mut bounded)?;
                let mut diagnostic = String::from_utf8_lossy(&bounded).into_owned();
                // Do not return arbitrary lengthy diagnostics.
                diagnostic.truncate(diagnostic.floor_char_boundary(4096.min(diagnostic.len())));
                message.push_str(&format!("Brett writer refused or failed ({status}): "));
                message.push_str(diagnostic.trim());
                return Err(fail(message));
            }
            // The child has exited: no ignored missing leaf, full strict
            // resource scan, then the independent complete-family readback.
            let bytes = monitor_dir(output, false)
                .map_err(|e| fail(format!("Brett final output scan: {e}")))?
                .checked_add(
                    monitor_dir(scratch, false)
                        .map_err(|e| fail(format!("Brett final scratch scan: {e}")))?,
                )
                .ok_or_else(|| fail("Stage size overflow"))?;
            if bytes > MAX_OUTPUT || log.metadata()?.len() > MAX_STDERR {
                return Err(fail("Brett writer exceeded stage or diagnostics bound"));
            }
            return Ok(());
        }
        // Only within the live observation window may an enumerated leaf
        // disappear via the writer's atomic temporary-to-companion rename.
        let bytes = monitor_dir(output, true)
            .map_err(|e| fail(format!("Brett live output scan: {e}")))?
            .checked_add(
                monitor_dir(scratch, true)
                    .map_err(|e| fail(format!("Brett live scratch scan: {e}")))?,
            )
            .ok_or_else(|| fail("Stage size overflow"))?;
        if bytes > MAX_OUTPUT || log.metadata()?.len() > MAX_STDERR {
            return Err(fail("Brett writer exceeded stage or diagnostics bound"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn execute_inner(
    receipt: &mut BrettWriteReceipt,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    cancel.check()?;
    let p = plan_brett_write(
        &receipt.plan.source,
        &receipt.plan.destination,
        receipt.plan.destination_format,
        &receipt.plan.helper,
    )?;
    receipt.executable_sha256 = Some(stream_hash(&p.helper, MAX_SOURCE, None, cancel)?.1);
    let stage = tempfile::Builder::new()
        .prefix(".plybridge-brett-")
        .tempdir_in(
            p.destination
                .parent()
                .ok_or_else(|| fail("Missing output parent"))?,
        )?;
    let owned = stage.path().to_owned();
    let result = (|| {
        let copied = owned.join("source.pgn");
        let family = owned.join("family");
        let scratch = owned.join("scratch");
        fs::create_dir(&family)?;
        fs::create_dir(&scratch)?;
        let (bytes, source_sha) = stream_hash(&p.source, MAX_SOURCE, Some(&copied), cancel)?;
        receipt.source_bytes = bytes;
        receipt.source_sha256 = Some(source_sha.clone());
        let (digest, coverage) = strict_source(&copied, cancel)?;
        progress(Progress {
            phase: Phase::Writing,
            records: 0,
        });
        run_writer(
            &p.helper,
            &copied,
            &family,
            p.destination_format,
            &scratch,
            &owned.join("stderr"),
            cancel,
        )?;
        progress(Progress {
            phase: Phase::Verifying,
            records: 0,
        });
        let verification = compare_family(digest, coverage, &family, p.destination_format, cancel)?;
        let equal = verification.logical.equal;
        receipt.verification = Some(verification);
        if !equal {
            return Err(fail(
                "Reopened Brett family differs in exact authored PGN content",
            ));
        }
        progress(Progress {
            phase: Phase::Finalizing,
            records: receipt
                .verification
                .as_ref()
                .expect("verified")
                .logical
                .source_records,
        });
        if stream_hash(&p.source, MAX_SOURCE, None, cancel)? != (bytes, source_sha) {
            return Err(fail(
                "Original source changed during conversion; no publication",
            ));
        }
        if stream_hash(&p.helper, MAX_SOURCE, None, cancel)?.1
            != *receipt.executable_sha256.as_ref().expect("helper hash")
        {
            return Err(fail(
                "Helper executable changed during conversion; no publication",
            ));
        }
        let (_, _, names) = exact_family(&family, p.destination_format)?;
        for name in names {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(family.join(name))?
                .sync_all()?;
        }
        cancel.check()?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        File::open(&family)?.sync_all()?;
        si4_output::rename_no_replace(&family, &p.destination)?;
        // Already published complete verified directory; do not misreport
        // durability warnings as a rollback or failure.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(parent) = p.destination.parent()
            && let Err(e) = File::open(parent).and_then(|f| f.sync_all())
        {
            receipt.warnings.push(format!(
                "Verified family published; parent durability sync failed: {e}"
            ));
        }
        receipt.warnings.push("Complete verified family published to a new folder; original authored PGN has zero permitted losses. Target-generated metadata normalization and observed coverage are reported separately.".into());
        Ok(())
    })();
    if let Err(e) = stage.close() {
        receipt.staging_residue = Some(owned);
        receipt
            .warnings
            .push(format!("Could not remove private staging: {e}"));
    }
    result
}

pub fn execute_brett_write(
    plan: BrettWritePlan,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> BrettWriteReceipt {
    let start = Instant::now();
    let mut receipt = BrettWriteReceipt {
        schema_version: 1,
        plan,
        outcome: Outcome::Failed,
        executable_sha256: None,
        source_sha256: None,
        source_bytes: 0,
        verification: None,
        errors: vec![],
        warnings: vec![],
        staging_residue: None,
        elapsed_ms: 0,
    };
    match execute_inner(&mut receipt, cancel, &mut progress) {
        Ok(()) => receipt.outcome = Outcome::Completed,
        Err(Failure { message, cancelled }) => {
            receipt.outcome = if cancelled {
                Outcome::Cancelled
            } else {
                Outcome::Failed
            };
            receipt.errors.push(message);
        }
    }
    receipt.elapsed_ms = start.elapsed().as_millis().min(u64::MAX as u128) as u64;
    receipt
}

/// Export the exact writer receipt to a fresh file without replacing it.
pub fn export_brett_receipt(path: &Path, receipt: &BrettWriteReceipt) -> Result<()> {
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
mod monitor_tests {
    use super::*;

    #[test]
    fn enumerated_leaf_renamed_during_live_scan_is_not_a_final_exception() {
        let dir = tempfile::tempdir().unwrap();
        let temporary = dir.path().join("database.cbh.tmp");
        let final_member = dir.path().join("database.cbh");
        fs::write(&temporary, b"temporary companion").unwrap();
        let enumerated = fs::read_dir(dir.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(enumerated, temporary);
        fs::rename(&temporary, &final_member).unwrap();
        assert!(monitored_leaf(&enumerated, true).unwrap().is_none());
        assert!(monitored_leaf(&enumerated, false).is_err());
        assert_eq!(
            monitor_dir(dir.path(), false).unwrap(),
            b"temporary companion".len() as u64
        );
        assert!(monitor_dir(&dir.path().join("missing-stage"), true).is_err());
        fs::create_dir(dir.path().join("unexpected-subdir")).unwrap();
        assert!(monitor_dir(dir.path(), true).is_err());
        assert!(monitor_dir(dir.path(), false).is_err());
        #[cfg(unix)]
        {
            fs::remove_dir(dir.path().join("unexpected-subdir")).unwrap();
            std::os::unix::fs::symlink(&final_member, dir.path().join("unexpected-link")).unwrap();
            assert!(monitor_dir(dir.path(), true).is_err());
            assert!(monitor_dir(dir.path(), false).is_err());
        }
    }
}
