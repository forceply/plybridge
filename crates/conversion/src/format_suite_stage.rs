//! Owned scratch admission and exact authored PGN prefix selection. The disk
//! guard observes usage periodically; it is not an operating-system quota.
use crate::{
    Cancel, Logical, NativeError, NativeResult, Phase, PlayableRecord, Progress, RecordAttributes,
    Result, fail, pgn,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

const MIN_FREE_RESERVE: u64 = 1 << 30;

/// Retain at least 1 GiB and proportionally more for large requested suites.
/// This is an observed free-space guard, not an OS-enforced quota.
pub(crate) fn safety_reserve(budget: u64) -> u64 {
    MIN_FREE_RESERVE.max(budget / 8)
}
const GUARD_INTERVAL: Duration = Duration::from_millis(100);
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 4096;

fn regular(m: &Metadata, directory: bool) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and other reparse points, not just symlinks.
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn available_space(path: &Path) -> Result<u64> {
    let info = rustix::fs::statvfs(path)
        .map_err(|e| fail(format!("Cannot measure scratch free space: {e}")))?;
    info.f_bavail
        .checked_mul(info.f_frsize)
        .ok_or_else(|| fail("Scratch free-space measurement overflow"))
}

#[cfg(windows)]
#[allow(unsafe_code)] // One bounded, synchronous Windows filesystem query.
fn available_space(path: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(fail("Scratch path contains a NUL"));
    }
    // The API also requires a trailing separator for UNC share roots.
    if !wide.ends_with(&[u16::from(b'\\')]) && !wide.ends_with(&[u16::from(b'/')]) {
        wide.push(u16::from(b'\\'));
    }
    wide.push(0);
    let mut free = 0u64;
    // SAFETY: wide is NUL-terminated, remains alive for the call and free is
    // writable. Other optional output pointers may be null per the API.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(fail(format!(
            "Cannot measure scratch free space: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(free)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn available_space(_: &Path) -> Result<u64> {
    Err(fail(
        "Scratch free-space measurement unavailable on this platform",
    ))
}

/// Preserve the raw I/O cause until the Windows live-tree retry decision.
/// Policy failures, the scratch root itself, and the volume check never retry.
#[derive(Debug)]
pub(crate) enum ScanFailure {
    Io {
        operation: &'static str,
        path: PathBuf,
        error: std::io::Error,
        descendant: bool,
    },
    Policy(crate::Failure),
}
impl ScanFailure {
    pub(crate) fn io(
        operation: &'static str,
        path: &Path,
        error: std::io::Error,
        descendant: bool,
    ) -> Self {
        Self::Io {
            operation,
            path: path.to_owned(),
            error,
            descendant,
        }
    }
    pub(crate) fn into_failure(self) -> crate::Failure {
        match self {
            Self::Io {
                operation,
                path,
                error,
                ..
            } => fail(format!("Scratch {operation} {}: {error}", path.display())),
            Self::Policy(error) => error,
        }
    }
    fn retryable_windows_descendant(&self) -> bool {
        matches!(self, Self::Io { error, descendant: true, .. } if error.raw_os_error() == Some(5))
    }
}
impl From<crate::Failure> for ScanFailure {
    fn from(error: crate::Failure) -> Self {
        Self::Policy(error)
    }
}

/// Bounded non-following walk of only our owned tree. Files may disappear
/// during legitimate stage cleanup; a vanished entry contributes no bytes.
/// A failed observation never provides a partial byte count.
fn observed_bytes_once(path: &Path, budget: u64) -> std::result::Result<u64, ScanFailure> {
    fn walk(
        p: &Path,
        depth: usize,
        entries: &mut usize,
        bytes: &mut u64,
        budget: u64,
    ) -> std::result::Result<(), ScanFailure> {
        if depth > MAX_DEPTH {
            return Err(
                fail("Scratch directory nesting exceeded observed protection bound").into(),
            );
        }
        let listing = match fs::read_dir(p) {
            Ok(x) => x,
            Err(e) if depth > 0 && e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(ScanFailure::io("directory enumeration", p, e, depth > 0)),
        };
        for entry in listing {
            let entry = entry
                .map_err(|e| ScanFailure::io("directory entry enumeration", p, e, depth > 0))?;
            *entries += 1;
            if *entries > MAX_ENTRIES {
                return Err(fail("Scratch entry count exceeded observed protection bound").into());
            }
            let leaf = entry.path();
            let meta = match leaf.symlink_metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(ScanFailure::io("entry metadata", &leaf, e, true)),
            };
            if regular(&meta, true) {
                walk(&leaf, depth + 1, entries, bytes, budget)?;
            } else if regular(&meta, false) {
                *bytes = bytes
                    .checked_add(meta.len())
                    .ok_or_else(|| fail("Scratch byte count overflow"))?;
                if *bytes > budget {
                    return Err(fail(format!(
                        "Observed scratch bytes exceeded the selected {budget}-byte ceiling"
                    ))
                    .into());
                }
            } else {
                return Err(
                    fail("Unexpected symlink, reparse point or non-regular scratch entry").into(),
                );
            }
        }
        Ok(())
    }
    let root = path
        .symlink_metadata()
        .map_err(|e| ScanFailure::io("root metadata", path, e, false))?;
    if !regular(&root, true) {
        return Err(fail("Scratch root is no longer a regular directory").into());
    }
    let mut bytes = 0;
    walk(path, 0, &mut 0, &mut bytes, budget)?;
    Ok(bytes)
}

const WINDOWS_SCAN_RETRIES: usize = 4;
pub(crate) const WINDOWS_SCAN_RETRY_DELAY: Duration = Duration::from_millis(25);

/// Windows may temporarily deny a second handle while a helper is deleting
/// or renaming an enumerated staging member (ERROR_ACCESS_DENIED, Win32 5).
/// Do not treat denied paths as absent: abandon the partial count, restart
/// the entire walk, and require a successful full observation. Persistent
/// denial still interrupts the suite. The endpoint also requires a complete
/// final scan and independent source/family readback before admitting results.
pub(crate) fn retry_observation(
    windows: bool,
    mut scan: impl FnMut() -> std::result::Result<u64, ScanFailure>,
    mut before_retry: impl FnMut() -> Result<()>,
) -> Result<u64> {
    for attempt in 0..=WINDOWS_SCAN_RETRIES {
        match scan() {
            Ok(bytes) => return Ok(bytes),
            Err(e)
                if windows
                    && attempt < WINDOWS_SCAN_RETRIES
                    && e.retryable_windows_descendant() =>
            {
                before_retry()?;
            }
            Err(e) => return Err(e.into_failure()),
        }
    }
    unreachable!("last observation never retries")
}

fn check_space(root: &Path, budget: u64) -> Result<()> {
    let free = available_space(root)?;
    let reserve = safety_reserve(budget);
    if free < reserve {
        return Err(fail(format!(
            "Scratch volume has {free} free bytes, below the {reserve}-byte safety reserve"
        )));
    }
    Ok(())
}

fn measure(root: &Path, budget: u64) -> Result<()> {
    retry_observation(
        cfg!(windows),
        || observed_bytes_once(root, budget),
        || {
            // Keep the free-space protection active even during a retry; it may
            // never be hidden by a transient metadata race.
            check_space(root, budget)?;
            thread::sleep(WINDOWS_SCAN_RETRY_DELAY);
            Ok(())
        },
    )?;
    check_space(root, budget)
}

/// Drop stops and joins the watcher before the owned tempdir is removed. The
/// observer only cancels its own linked token; the caller remains reusable.
pub(crate) struct SuiteStage {
    dir: Option<tempfile::TempDir>,
    budget: u64,
    cancel: Cancel,
    guard: Cancel,
    issue: Arc<Mutex<Option<String>>>,
    stop: mpsc::Sender<()>,
    watcher: Option<JoinHandle<()>>,
}
impl SuiteStage {
    pub(crate) fn new(parent: &Path, budget: u64, cancel: &Cancel) -> Result<Self> {
        cancel.check()?;
        if budget == 0 {
            return Err(fail("Scratch ceiling must be positive"));
        }
        if !regular(&parent.symlink_metadata()?, true) {
            return Err(fail(
                "Select a regular scratch directory, not a symlink or reparse point",
            ));
        }
        let parent = parent.canonicalize()?;
        let required = budget
            .checked_add(safety_reserve(budget))
            .ok_or_else(|| fail("Scratch ceiling plus safety reserve overflows"))?;
        let free = available_space(&parent)?;
        if free < required {
            return Err(fail(format!(
                "Scratch volume has {free} free bytes; selected ceiling plus safety reserve needs {required}"
            )));
        }
        let dir = tempfile::Builder::new()
            .prefix("plybridge-format-suite-")
            .tempdir_in(parent)?;
        measure(dir.path(), budget)?;
        let guard = Cancel::default();
        let scoped = cancel.linked(&guard);
        let issue = Arc::new(Mutex::new(None));
        let (stop, signal) = mpsc::channel::<()>();
        let root = dir.path().to_owned();
        let thread_guard = guard.clone();
        let thread_issue = issue.clone();
        let watcher = thread::Builder::new()
            .name("plybridge-format-space".to_owned())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = signal.recv_timeout(GUARD_INTERVAL)
                {
                    if let Err(error) = measure(&root, budget) {
                        record_issue(&thread_issue, &thread_guard, error.message);
                        break;
                    }
                }
            })?;
        Ok(Self {
            dir: Some(dir),
            budget,
            cancel: scoped,
            guard,
            issue,
            stop,
            watcher: Some(watcher),
        })
    }
    pub(crate) fn root(&self) -> &Path {
        self.dir.as_ref().expect("open scratch tree").path()
    }
    pub(crate) fn cancel(&self) -> &Cancel {
        &self.cancel
    }
    pub(crate) fn guard_error(&self) -> Option<String> {
        self.issue.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(issue) = self.guard_error() {
            return Err(fail(issue));
        }
        self.cancel.check()?;
        if let Err(error) = measure(self.root(), self.budget) {
            record_issue(&self.issue, &self.guard, error.message.clone());
            return Err(error);
        }
        self.cancel.check().map_err(Into::into)
    }
    fn stop_watcher(&mut self) -> bool {
        let _ = self.stop.send(());
        self.watcher
            .take()
            .is_none_or(|watcher| watcher.join().is_ok())
    }
    /// Explicitly close on every ordinary operation result, not only success.
    /// TempDir Drop remains a best-effort fallback during unwinding.
    pub(crate) fn close(mut self) -> Result<()> {
        let path = self.root().to_path_buf();
        let watched = self.stop_watcher();
        self.dir
            .take()
            .expect("owned scratch tree")
            .close()
            .map_err(|e| {
                fail(format!(
                    "Could not remove owned scratch {}: {e}",
                    path.display()
                ))
            })?;
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(fail(format!(
                    "Owned scratch cleanup incomplete: {}",
                    path.display()
                )));
            }
            Err(e) => {
                return Err(fail(format!(
                    "Unable to verify scratch cleanup at {}: {e}",
                    path.display()
                )));
            }
        }
        if !watched {
            return Err(fail(
                "Scratch observer panicked; cleanup completed but monitoring not qualified",
            ));
        }
        Ok(())
    }
}
impl Drop for SuiteStage {
    fn drop(&mut self) {
        let _ = self.stop_watcher();
    }
}
fn record_issue(issue: &Mutex<Option<String>>, guard: &Cancel, message: String) {
    let mut slot = issue.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(message);
    }
    guard.cancel();
}

#[derive(Debug, Clone)]
pub(crate) struct SelectedPrefix {
    pub records: u64,
    pub logical_digest: String,
    pub source_sha256: String,
    pub source_bytes: u64,
    pub canonical_bytes: u64,
    pub source_exhausted: bool,
}

fn digest_file(path: &Path, limit: u64, cancel: &Cancel) -> Result<(u64, String)> {
    let metadata = path.symlink_metadata()?;
    if !regular(&metadata, false) || metadata.len() > limit {
        return Err(fail(
            "Input must be a regular file within the selected byte limit",
        ));
    }
    let mut file = File::open(path)?;
    let mut sha = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        cancel.check()?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes = bytes
            .checked_add(n as u64)
            .ok_or_else(|| fail("Input byte count overflow"))?;
        if bytes > limit || bytes > metadata.len() {
            return Err(fail(
                "Input grew during hashing or exceeds selected byte limit",
            ));
        }
        sha.update(&buffer[..n]);
    }
    let after = path.symlink_metadata()?;
    if !regular(&after, false) || bytes != metadata.len() || bytes != after.len() {
        return Err(fail("Input changed during hashing"));
    }
    Ok((bytes, format!("{:x}", sha.finalize())))
}

pub(crate) fn verify_original(
    source: &Path,
    prefix: &SelectedPrefix,
    cancel: &Cancel,
) -> Result<()> {
    let (bytes, digest) = digest_file(source, prefix.source_bytes, cancel)?;
    if bytes != prefix.source_bytes || digest != prefix.source_sha256 {
        return Err(fail("Original PGN bytes changed during format comparison"));
    }
    Ok(())
}

fn contains_null(line: &chessdb::record::Line) -> bool {
    line.moves.iter().any(|node| {
        gigachess::Move(node.word).is_null() || node.alternatives.iter().any(contains_null)
    })
}
fn authored(game: plybyte::Game) -> NativeResult<PlayableRecord> {
    let h = &game.header;
    if [&h.white, &h.black, &h.event, &h.site]
        .iter()
        .any(|e| e.id.is_some())
    {
        return Err(NativeError::Unsupported("Source contains local entity IDs"));
    }
    if contains_null(&game.line) {
        return Err(NativeError::Unsupported(
            "Analysis null move is not admitted to the authored-game format suite",
        ));
    }
    let attributes = RecordAttributes::authored(&game)?;
    Ok(PlayableRecord { game, attributes })
}

struct BoundedWriter<W> {
    out: W,
    bytes: u64,
    limit: u64,
}
impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let end = self
            .bytes
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| std::io::Error::other("Canonical bytes overflow"))?;
        if end > self.limit {
            return Err(std::io::Error::other(
                "Canonical PGN exceeds selected byte limit",
            ));
        }
        let n = self.out.write(bytes)?;
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

// Only remove a file actually created by this call; an occupied destination
// is never acquired. The enclosing SuiteStage also owns all scratch residue.
struct FreshFile(Option<PathBuf>);
impl Drop for FreshFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn select_prefix(
    source: &Path,
    dest: &Path,
    record_limit: u64,
    byte_limit: u64,
    source_byte_limit: u64,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<SelectedPrefix> {
    cancel.check()?;
    if record_limit == 0 || byte_limit == 0 || source_byte_limit == 0 {
        return Err(fail("Source record and byte ceilings must be positive"));
    }
    let (source_bytes, source_sha256) = digest_file(source, source_byte_limit, cancel)?;
    let input = File::open(source)?;
    let file = File::create_new(dest)?;
    let mut cleanup = FreshFile(Some(dest.to_owned()));
    let mut output = BoundedWriter {
        out: BufWriter::new(file),
        bytes: 0,
        limit: byte_limit,
    };
    let mut logical = Logical::new();
    let mut count = 0u64;
    let mut selected_limit = false;
    let status = pgn::read_pgn(BufReader::new(input), cancel, |game| {
        cancel.check()?;
        let record = authored(game)?;
        logical.add(&record)?;
        pgn::write_pgn(&record.game, &mut output, cancel)?;
        count += 1;
        progress(Progress {
            phase: Phase::Writing,
            total_records: None,
            records: count,
        });
        if count == record_limit {
            selected_limit = true;
            // Deliberate stop after the selected *complete* record, not before
            // validating it. The unselected suffix is not claimed valid.
            return Err(NativeError::Cancelled);
        }
        Ok(())
    });
    cancel.check()?;
    let source_exhausted = match status {
        Ok(n) if !selected_limit && n == count => true,
        Err(NativeError::Cancelled) if selected_limit && count == record_limit => false,
        Ok(_) => return Err(fail("PGN parser record count differs from selected prefix")),
        Err(e) => return Err(e.into()),
    };
    if count == 0 {
        return Err(fail("No complete authored games in selected PGN"));
    }
    output.flush()?;
    output.out.get_ref().sync_all()?;
    let canonical_bytes = output.bytes;
    drop(output);
    let mut reopened = Logical::new();
    let reopened_records = pgn::read_pgn(BufReader::new(File::open(dest)?), cancel, |game| {
        let record = authored(game)?;
        reopened.add(&record)?;
        progress(Progress {
            phase: Phase::Verifying,
            total_records: None,
            records: reopened.count,
        });
        Ok(())
    })?;
    let expected = logical.finish();
    let actual = reopened.finish();
    if expected != actual
        || count != expected.0
        || count != reopened_records
        || dest.metadata()?.len() != canonical_bytes
    {
        return Err(fail(
            "Canonical selected prefix failed independent exact logical readback",
        ));
    }
    let prefix = SelectedPrefix {
        records: count,
        logical_digest: expected.1,
        source_sha256,
        source_bytes,
        canonical_bytes,
        source_exhausted,
    };
    verify_original(source, &prefix, cancel)?;
    cancel.check()?;
    cleanup.0 = None;
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RICH: &str = r#"[Event "Synthetic suite"]
[Site "Test venue"]
[Date "2026.01.01"]
[Round "1"]
[White "Alice"]
[Black "Bob"]
[Result "1-0"]

{Opening note} 1. e4 $1 {Central control} (1. d4 d5 {Alternate} 2. c4) e5 2. Nf3 Nc6 1-0
"#;
    const SIMPLE: &str = r#"[Event "Synthetic suite second"]
[Site "Test venue"]
[Date "2026.01.02"]
[Round "2"]
[White "Carol"]
[Black "Dan"]
[Result "0-1"]

1. d4 d5 2. c4 e6 0-1
"#;
    const BUDGET: u64 = 2 * 1024 * 1024;

    #[test]
    fn safety_reserve_scales_without_overflow() {
        assert_eq!(safety_reserve(1), 1 << 30);
        assert_eq!(safety_reserve(2 << 30), 1 << 30);
        assert_eq!(safety_reserve(32 << 30), 4 << 30);
        assert_eq!(safety_reserve(64 << 30), 8 << 30);
        assert_eq!(safety_reserve(u64::MAX), u64::MAX / 8);
    }

    #[test]
    fn rich_ordered_selected_prefix_and_original_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cancel::default();
        let stage = SuiteStage::new(dir.path(), BUDGET, &c).unwrap();
        let src = dir.path().join("original.pgn");
        let original = format!("{RICH}\n{SIMPLE}");
        fs::write(&src, &original).unwrap();
        let dst = stage.root().join("sample.pgn");
        let selected =
            select_prefix(&src, &dst, 1, BUDGET, BUDGET, stage.cancel(), |_| {}).unwrap();
        assert_eq!(selected.records, 1);
        assert!(!selected.source_exhausted);
        assert_eq!(selected.source_bytes, original.len() as u64);
        assert_eq!(selected.canonical_bytes, dst.metadata().unwrap().len());
        let canonical = fs::read_to_string(&dst).unwrap();
        assert!(canonical.contains("Central control") && canonical.contains("Alternate"));
        assert!(!canonical.contains("Carol"));
        assert_eq!(fs::read_to_string(&src).unwrap(), original);
        verify_original(&src, &selected, &c).unwrap();
        let all = select_prefix(
            &src,
            &stage.root().join("all.pgn"),
            5,
            BUDGET,
            BUDGET,
            stage.cancel(),
            |_| {},
        )
        .unwrap();
        assert_eq!(all.records, 2);
        assert!(all.source_exhausted);
        assert_ne!(all.logical_digest, selected.logical_digest);
        let exactly = select_prefix(
            &src,
            &stage.root().join("exactly.pgn"),
            2,
            BUDGET,
            BUDGET,
            stage.cancel(),
            |_| {},
        )
        .unwrap();
        assert_eq!(exactly.logical_digest, all.logical_digest);
        assert!(
            !exactly.source_exhausted,
            "record-limit stop is conservative"
        );
        let root = stage.root().to_owned();
        stage.check().unwrap();
        drop(stage);
        assert!(!root.exists());
        assert!(c.check().is_ok());
    }

    #[test]
    fn malformed_selected_record_cancellation_and_collision_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("source.pgn");
        let dst = dir.path().join("sample.pgn");
        let malformed = SIMPLE.replace("2. c4 e6", "2. Qh9 e6");
        fs::write(&src, format!("{RICH}\n{malformed}")).unwrap();
        let c = Cancel::default();
        assert!(select_prefix(&src, &dst, 2, BUDGET, BUDGET, &c, |_| {}).is_err());
        assert!(!dst.exists());
        // The selected first record is complete. No claim about suffix.
        let first = select_prefix(&src, &dst, 1, BUDGET, BUDGET, &c, |_| {}).unwrap();
        assert_eq!(first.records, 1);
        assert!(!first.source_exhausted);
        let original_dst = fs::read(&dst).unwrap();
        assert!(select_prefix(&src, &dst, 1, BUDGET, BUDGET, &c, |_| {}).is_err());
        assert_eq!(fs::read(&dst).unwrap(), original_dst);
        fs::remove_file(&dst).unwrap();
        fs::write(&src, RICH).unwrap();
        let stopped = Cancel::default();
        assert!(
            select_prefix(&src, &dst, 1, BUDGET, BUDGET, &stopped, |_| stopped
                .cancel())
            .unwrap_err()
            .cancelled
        );
        assert!(!dst.exists());
        assert!(select_prefix(&src, &dst, 1, 8, BUDGET, &c, |_| {}).is_err());
        assert!(select_prefix(&src, &dst, 1, BUDGET, 8, &c, |_| {}).is_err());
        assert!(!dst.exists());
        let analysis = SIMPLE.replace("2. c4 e6", "2. -- e6");
        fs::write(&src, analysis).unwrap();
        assert!(select_prefix(&src, &dst, 1, BUDGET, BUDGET, &c, |_| {}).is_err());
        assert!(!dst.exists());
    }

    #[test]
    fn source_change_same_size_rejected_and_existing_receipt_rechecks() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("source.pgn");
        let dst = dir.path().join("sample.pgn");
        let changed = RICH.replace("Alice", "Carol");
        assert_eq!(changed.len(), RICH.len());
        fs::write(&src, RICH).unwrap();
        let c = Cancel::default();
        let prefix = select_prefix(&src, &dst, 1, BUDGET, BUDGET, &c, |_| {}).unwrap();
        fs::write(&src, &changed).unwrap();
        assert!(verify_original(&src, &prefix, &c).is_err());
        fs::write(&src, RICH).unwrap();
        fs::remove_file(&dst).unwrap();
        let err = select_prefix(&src, &dst, 1, BUDGET, BUDGET, &c, |progress| {
            if matches!(progress.phase, Phase::Verifying) {
                fs::write(&src, &changed).unwrap();
            }
        })
        .unwrap_err();
        assert!(err.message.contains("changed"));
        assert!(!dst.exists());
        assert_eq!(fs::read_to_string(&src).unwrap(), changed);
    }

    fn denied_descendant() -> ScanFailure {
        ScanFailure::io(
            "entry metadata",
            Path::new("owned/temporary"),
            std::io::Error::from_raw_os_error(5),
            true,
        )
    }

    #[test]
    fn windows_transient_denial_requires_full_successful_rescan() {
        let mut attempts = 0;
        let mut retries = 0;
        let bytes = retry_observation(
            true,
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(denied_descendant())
                } else {
                    Ok(8192)
                }
            },
            || {
                retries += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!((bytes, attempts, retries), (8192, 3, 2));

        // A persistent denial is never treated as a zero-byte/missing leaf.
        let mut attempts = 0;
        let err = retry_observation(
            true,
            || {
                attempts += 1;
                Err(denied_descendant())
            },
            || Ok(()),
        )
        .unwrap_err();
        assert_eq!(attempts, WINDOWS_SCAN_RETRIES + 1);
        assert!(err.message.contains("entry metadata") && err.message.contains("os error 5"));

        // A successful retry must still meet every policy constraint; even
        // the first retry cannot hide a newly observed budget violation.
        let mut attempts = 0;
        let err = retry_observation(
            true,
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(denied_descendant())
                } else {
                    Err(fail("Observed scratch bytes exceeded ceiling").into())
                }
            },
            || Ok(()),
        )
        .unwrap_err();
        assert_eq!(attempts, 2);
        assert!(err.message.contains("ceiling"));
    }

    #[test]
    fn windows_denial_retry_does_not_relax_root_policy_platform_or_free_space() {
        for error in [
            ScanFailure::io(
                "root metadata",
                Path::new("owned"),
                std::io::Error::from_raw_os_error(5),
                false,
            ),
            ScanFailure::io(
                "entry metadata",
                Path::new("owned/temporary"),
                std::io::Error::from_raw_os_error(2),
                true,
            ),
            fail("Unexpected symlink or non-regular scratch entry").into(),
        ] {
            let mut error = Some(error);
            assert!(
                retry_observation(
                    true,
                    || Err(error.take().expect("must not retry")),
                    || panic!("must not retry")
                )
                .is_err()
            );
        }
        assert!(
            retry_observation(
                false,
                || Err(denied_descendant()),
                || panic!("must not retry on non-Windows")
            )
            .is_err()
        );
        let err = retry_observation(
            true,
            || Err(denied_descendant()),
            || Err(fail("Scratch volume below safety reserve")),
        )
        .unwrap_err();
        assert!(err.message.contains("safety reserve"));
    }

    #[test]
    fn observed_budget_interrupts_only_scoped_token_and_drops_tree() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cancel::default();
        let stage = SuiteStage::new(dir.path(), 128, &c).unwrap();
        let root = stage.root().to_owned();
        fs::write(root.join("overflow"), vec![0; 129]).unwrap();
        let started = std::time::Instant::now();
        while stage.cancel().check().is_ok() && started.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(stage.cancel().check().is_err());
        assert!(stage.guard_error().unwrap().contains("ceiling"));
        assert!(!stage.check().unwrap_err().cancelled);
        assert!(c.check().is_ok());
        drop(stage);
        assert!(!root.exists());
        assert!(SuiteStage::new(dir.path(), u64::MAX, &c).is_err());
        let stopped = Cancel::default();
        let stage = SuiteStage::new(dir.path(), 128, &stopped).unwrap();
        stopped.cancel();
        assert!(stage.check().unwrap_err().cancelled);
        assert!(stage.guard_error().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_refused_not_followed_and_external_file_preserved() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let sentinel = target.join("sentinel");
        fs::write(&sentinel, "protected").unwrap();
        let alias = dir.path().join("alias");
        symlink(&target, &alias).unwrap();
        let c = Cancel::default();
        assert!(SuiteStage::new(&alias, BUDGET, &c).is_err());
        let stage = SuiteStage::new(dir.path(), BUDGET, &c).unwrap();
        symlink(&target, stage.root().join("alias")).unwrap();
        assert!(stage.check().is_err());
        drop(stage);
        assert_eq!(fs::read_to_string(sentinel).unwrap(), "protected");
        let source_alias = dir.path().join("input.pgn");
        symlink(target.join("sentinel"), &source_alias).unwrap();
        assert!(
            select_prefix(
                &source_alias,
                &dir.path().join("output.pgn"),
                1,
                BUDGET,
                BUDGET,
                &c,
                |_| {}
            )
            .is_err()
        );
    }
}
