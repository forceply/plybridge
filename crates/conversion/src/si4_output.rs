//! Fresh SI4 family output. ScidVault's internal publication is confined to
//! our owned staging; only a fully reopened complete directory gets renamed.
use crate::{
    Cancel, Failure, Format, Logical, Losses, NativeError, NativeResult, Phase, Plan,
    PlayableRecord, Policy, Progress, Receipt, RecordAttributes, Result, SourceCoverage,
    WORKER_STACK_BYTES, comparison, fail, project, validate_coverage, visit_accounted,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::fs::File;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::Duration,
};
const MEMBERS: [&str; 3] = ["database.si4", "database.sg4", "database.sn4"];
const CHANNEL_RECORDS: usize = 4;
pub(crate) const DIGEST_SCHEMA: &str = "plybridge-si4-portable-v1-sha256";

pub(crate) fn available() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos", windows))
}

/// Ordinary authored portable source is the complete admitted semantic
/// contract. Explicit compatible projection omits and counts original
/// native-only facts and local entity IDs, not a silent format rewrite.
pub(crate) fn prepare_source(
    r: &mut PlayableRecord,
    policy: Policy,
    loss: &mut Losses,
    ordinal: u64,
) -> NativeResult<()> {
    match policy {
        Policy::Strict => {
            let a = RecordAttributes::authored(&r.game)?;
            let h = &r.game.header;
            if r.attributes != a
                || [&h.white, &h.black, &h.event, &h.site]
                    .iter()
                    .any(|e| e.id.is_some())
            {
                return Err(NativeError::Unsupported(
                    "SI4 strict output requires portable authored facts and no source-local entity IDs; explicit SCID projection is required",
                ));
            }
            Ok(())
        }
        Policy::Scid4PortableProjection => {
            project(r, Format::Pgn, Policy::NativeProjection, loss, ordinal)
        }
        _ => Err(NativeError::Unsupported(
            "invalid SI4 destination projection policy",
        )),
    }
}

/// SCID creates its own name IDs, index provenance and physical count facts.
/// The admitted original authored Game (after any explicit source projection)
/// is independently compared in the portable domain, not in physical metadata.
fn normalize_destination(r: &mut PlayableRecord) -> NativeResult<()> {
    if r.attributes.kind != chessdb::record::records::RecordKind::Game {
        return Err(NativeError::Corrupt(
            "SI4 output contains non-game record".into(),
        ));
    }
    r.attributes = RecordAttributes::authored(&r.game)?;
    for entity in [
        &mut r.game.header.white,
        &mut r.game.header.black,
        &mut r.game.header.event,
        &mut r.game.header.site,
    ] {
        entity.id = None;
    }
    Ok(())
}

/// Validate the exact stage family; no symlinks, reparse aliases, extra files,
/// or partially published siblings are passed to final directory rename.
fn stage_header(folder: &Path) -> Result<PathBuf> {
    if !folder.symlink_metadata()?.file_type().is_dir() {
        return Err(fail("Staged SI4 output is not a regular directory"));
    }
    let mut count = 0;
    for entry in fs::read_dir(folder)? {
        let e = entry?;
        let name = e.file_name();
        if !name.to_str().is_some_and(|n| MEMBERS.contains(&n)) || !e.file_type()?.is_file() {
            return Err(fail("Unexpected or non-regular SI4 staging member"));
        }
        count += 1;
    }
    if count != MEMBERS.len() {
        return Err(fail("Incomplete staged SI4 family"));
    }
    Ok(folder.join(MEMBERS[0]))
}

fn destination_header(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        // A user-visible published family is a folder. Other user files
        // subsequently placed in it are harmless to read-only verification.
        for member in MEMBERS {
            if !path.join(member).symlink_metadata()?.file_type().is_file() {
                return Err(fail("SI4 output member missing or not regular"));
            }
        }
        return Ok(path.join(MEMBERS[0]));
    }
    Ok(path.to_owned())
}
pub(crate) fn destination_digest(
    path: &Path,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<Logical> {
    let header = destination_header(path)?;
    let mut logical = Logical::new();
    let mut coverage = SourceCoverage::default();
    visit_accounted(&header, Format::Scid4, cancel, &mut coverage, |mut r| {
        normalize_destination(&mut r)?;
        logical.add(&r)?;
        if logical.count.is_multiple_of(256) {
            progress(Progress {
                phase: Phase::Verifying,
                total_records: None,
                records: logical.count,
            });
        }
        Ok(())
    })?;
    if coverage.requires_projection_consent() {
        return Err(fail(
            "Reopened SI4 output has incomplete or nonplayable record coverage",
        ));
    }
    Ok(logical)
}

struct SourceProof {
    logical: Logical,
    coverage: SourceCoverage,
    losses: Losses,
    result: NativeResult<()>,
}
fn produce(p: &Plan, tx: SyncSender<NativeResult<PlayableRecord>>, cancel: &Cancel) -> SourceProof {
    let mut proof = SourceProof {
        logical: Logical::new(),
        coverage: SourceCoverage::default(),
        losses: Losses::default(),
        result: Ok(()),
    };
    proof.result = visit_accounted(
        &p.source,
        p.source_driver.format,
        cancel,
        &mut proof.coverage,
        |mut r| {
            cancel.check()?;
            prepare_source(&mut r, p.policy, &mut proof.losses, proof.logical.count + 1)?;
            proof.logical.add(&r)?;
            // sync_channel has a fixed memory bound. Dropping the receiver on
            // writer rejection/cancellation unblocks a full producer immediately.
            tx.send(Ok(r))
                .map_err(|_| NativeError::Internal("SI4 writer stopped consuming source".into()))?;
            Ok(())
        },
    );
    if let Err(e) = &proof.result {
        let _ = tx.send(Err(e.clone()));
    }
    proof
}

struct SourceIterator<'a, P> {
    rx: Receiver<NativeResult<PlayableRecord>>,
    cancel: &'a Cancel,
    progress: &'a mut P,
    consumed: u64,
    finished: bool,
}
impl<P: FnMut(Progress)> Iterator for SourceIterator<'_, P> {
    type Item = NativeResult<PlayableRecord>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        loop {
            if let Err(e) = self.cancel.check() {
                self.finished = true;
                return Some(Err(e));
            }
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(r) => {
                    if r.is_ok() {
                        self.consumed += 1;
                        if self.consumed.is_multiple_of(256) {
                            (self.progress)(Progress {
                                phase: Phase::Writing,
                                total_records: None,
                                records: self.consumed,
                            });
                        }
                    } else {
                        self.finished = true;
                    }
                    return Some(r);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.finished = true;
                    return None;
                }
            }
        }
    }
}

pub(crate) fn stage_family(
    p: &Plan,
    stage: &Path,
    receipt: &mut Receipt,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<Logical> {
    let (tx, rx) = mpsc::sync_channel(CHANNEL_RECORDS);
    let (written, proof) = thread::scope(|scope| -> Result<_> {
        let worker = thread::Builder::new()
            .name("plybridge-si4-source".into())
            .stack_size(WORKER_STACK_BYTES)
            .spawn_scoped(scope, move || produce(p, tx, cancel))?;
        // Writer consumes and drops the iterator on every return, waking a
        // blocked producer. Producer always joins before staging can publish.
        let written = scidvault::si4_export::create(
            stage,
            SourceIterator {
                rx,
                cancel,
                progress,
                consumed: 0,
                finished: false,
            },
            cancel,
        );
        let proof = worker
            .join()
            .map_err(|_| fail("SI4 source worker panicked"))?;
        Ok((written, proof))
    })?;
    receipt.source_coverage = proof.coverage;
    receipt.losses = proof.losses;
    if let Err(e) = &written {
        // Input errors are sent through the fallible iterator. If writer
        // itself rejected a record, its reason is more useful than the
        // expected producer disconnect.
        return Err(Failure::from(e.clone()));
    }
    proof.result?;
    validate_coverage(&receipt.source_coverage, p.policy)?;
    let written = written?;
    if written != proof.logical.count {
        return Err(fail("SI4 writer count differs from streamed source"));
    }
    receipt.written_records = written;
    stage_header(stage)?;
    Ok(proof.logical)
}

/// Portable SI4 comparison uses the same exact digest algorithm with an
/// explicit, distinct admission schema. Source-native fact loss is reported.
pub(crate) fn verify_stage(
    p: &Plan,
    stage: &Path,
    a: Logical,
    receipt: &mut Receipt,
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    stage_header(stage)?;
    progress(Progress {
        phase: Phase::Verifying,
        total_records: Some(a.count),
        records: 0,
    });
    let b = destination_digest(stage, cancel, |mut p| {
        p.total_records = Some(a.count);
        progress(p);
    })?;
    let mut v = comparison(
        a,
        b,
        p.policy,
        receipt.losses.clone(),
        receipt.source_coverage.clone(),
    );
    v.digest_schema = DIGEST_SCHEMA.into();
    let equal = v.equal;
    receipt.verification = Some(v);
    if !equal {
        return Err(fail(
            "Reopened SI4 family differs in exact admitted portable record content",
        ));
    }
    Ok(())
}

/// Same-volume atomic no-replace rename. Never use std::fs::rename fallback
/// (on POSIX an existing empty target directory could be overwritten).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{RenameFlags, renameat_with};
    let f = File::open(
        from.parent()
            .ok_or_else(|| std::io::Error::other("staging parent missing"))?,
    )?;
    let t = File::open(
        to.parent()
            .ok_or_else(|| std::io::Error::other("destination parent missing"))?,
    )?;
    renameat_with(
        &f,
        from.file_name()
            .ok_or_else(|| std::io::Error::other("staging name missing"))?,
        &t,
        to.file_name()
            .ok_or_else(|| std::io::Error::other("destination name missing"))?,
        RenameFlags::NOREPLACE,
    )?;
    Ok(())
}
#[cfg(windows)]
#[allow(unsafe_code)] // Audited MoveFileExW call; no replacement/copy flags.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    fn wide(p: &Path) -> std::io::Result<Vec<u16>> {
        let mut v = p.as_os_str().encode_wide().collect::<Vec<_>>();
        if v.contains(&0) {
            return Err(std::io::Error::other("NUL in path"));
        }
        v.push(0);
        Ok(v)
    }
    let f = wide(from)?;
    let t = wide(to)?;
    // SAFETY: two live, NUL-terminated UTF-16 path buffers; no replacement
    // or cross-volume copy flag. System operation is a directory rename.
    if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn rename_no_replace(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "atomic no-replace SI4 directory publication unavailable on this platform",
    ))
}

pub(crate) fn publish(stage: &Path, dest: &Path, receipt: &mut Receipt) -> Result<()> {
    stage_header(stage)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    File::open(stage)?.sync_all()?;
    rename_no_replace(stage, dest)?;
    // Directory is already atomically visible, complete and independently
    // verified. Do not call a post-publication durability warning "failure"
    // or remove a directory now owned by the caller.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(parent) = dest.parent()
        && let Err(e) = File::open(parent).and_then(|f| f.sync_all())
    {
        receipt.warnings.push(format!("Complete SI4 family published and verified; parent directory durability sync failed: {e}"));
    }
    receipt.warnings.push("Published a complete SI4 family in a new folder; open database.si4. Verification covers the exact admitted portable record projection, not newly generated SCID-local metadata.".into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consumer_cancel_unblocks_waiting_receive() {
        let (_tx, rx) = mpsc::sync_channel(1);
        let c = Cancel::default();
        let signal = c.clone();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            signal.cancel();
        });
        let mut progress = |_| {};
        let mut it = SourceIterator {
            rx,
            cancel: &c,
            progress: &mut progress,
            consumed: 0,
            finished: false,
        };
        assert!(matches!(it.next(), Some(Err(NativeError::Cancelled))));
        assert!(it.next().is_none());
        thread.join().unwrap();
    }
    #[test]
    fn producer_disconnect_unblocks_full_channel() {
        let (tx, rx) = mpsc::sync_channel::<u8>(1);
        tx.send(1).unwrap();
        let thread = thread::spawn(move || tx.send(2));
        drop(rx);
        assert!(thread.join().unwrap().is_err());
    }
    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn directory_no_replace_race() {
        let td = tempfile::tempdir().unwrap();
        let stage = td.path().join("stage");
        let final_dir = td.path().join("dest");
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("one"), b"complete").unwrap();
        fs::create_dir(&final_dir).unwrap();
        assert!(rename_no_replace(&stage, &final_dir).is_err());
        assert_eq!(fs::read_dir(&final_dir).unwrap().count(), 0);
        assert_eq!(fs::read(stage.join("one")).unwrap(), b"complete");
        fs::remove_dir(&final_dir).unwrap();
        fs::write(&final_dir, b"keep file").unwrap();
        assert!(rename_no_replace(&stage, &final_dir).is_err());
        assert_eq!(fs::read(&final_dir).unwrap(), b"keep file");
        fs::remove_file(&final_dir).unwrap();
        let protected = td.path().join("protected");
        fs::create_dir(&protected).unwrap();
        #[cfg(unix)]
        let link = std::os::unix::fs::symlink(&protected, &final_dir);
        #[cfg(windows)]
        let link = std::os::windows::fs::symlink_dir(&protected, &final_dir);
        match link {
            Ok(()) => {
                assert!(rename_no_replace(&stage, &final_dir).is_err());
                assert!(
                    final_dir
                        .symlink_metadata()
                        .unwrap()
                        .file_type()
                        .is_symlink()
                );
                assert_eq!(fs::read_dir(&protected).unwrap().count(), 0);
                #[cfg(unix)]
                fs::remove_file(&final_dir).unwrap();
                #[cfg(windows)]
                fs::remove_dir(&final_dir).unwrap();
            }
            Err(e) => {
                #[cfg(unix)]
                panic!("Failed to create symlink: {e}");
                #[cfg(windows)]
                eprintln!("Windows directory symlink test not available: {e}");
            }
        }
        rename_no_replace(&stage, &final_dir).unwrap();
        assert_eq!(fs::read(final_dir.join("one")).unwrap(), b"complete");
        assert!(!stage.exists());
    }
}
