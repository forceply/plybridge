//! Read adapters over the released ForcePly drivers. Bodies remain ChessDB
//! records, never an intermediate portable text serialization.
use crate::{Cancel, Format, NativeError, NativeResult, PlayableRecord, native};
use chessdb::{
    GameId,
    lifecycle::{LifecycleRead, RecordIdentityInspection, RecordState, StateSelection},
    query::{Eligibility, PageRequest},
    read::CoverageSummary,
    read::{Database as _, ProjectionCoverage, RecordRead},
    record::records::RecordKind,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

/// Evidence about the observed source scope. A preview can be partial; a
/// successful conversion has traversed the whole selected source family.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceCoverage {
    pub slots: u64,
    pub games: u64,
    pub analysis: u64,
    pub deleted: u64,
    pub nonplayable: u64,
    pub annotation_items: u64,
    pub omitted_annotation_items: u64,
    pub unresolved_attachments: u64,
    pub relocated_text: u64,
    pub language_labels_omitted: u64,
    pub symbol_roles_omitted: u64,
    pub decoding_fallback: u64,
    pub metadata_incomplete_records: u64,
    pub unspecified_coverage_records: u64,
    pub unsupported_annotation_codes: BTreeMap<u16, u64>,
    pub archive_members: u64,
    pub archive_asset_members: u64,
}
impl SourceCoverage {
    pub(crate) fn playable(&mut self, r: &PlayableRecord) {
        self.slots += 1;
        if r.attributes.kind == RecordKind::Analysis {
            self.analysis += 1;
        } else {
            self.games += 1;
        }
    }
    fn observe(&mut self, c: CoverageSummary) {
        match c {
            CoverageSummary::StoredLogical => {}
            CoverageSummary::NativeSource {
                observed,
                omitted,
                unresolved_attachments,
                relocated_text,
                language_labels_omitted,
                symbol_roles_omitted,
                decoding_fallback,
                metadata_incomplete,
                ..
            } => {
                self.annotation_items += observed;
                self.omitted_annotation_items += omitted;
                self.unresolved_attachments += unresolved_attachments;
                self.relocated_text += relocated_text;
                self.language_labels_omitted += language_labels_omitted;
                self.symbol_roles_omitted += symbol_roles_omitted;
                self.decoding_fallback += decoding_fallback;
                self.metadata_incomplete_records += u64::from(metadata_incomplete);
            }
            _ => self.unspecified_coverage_records += 1,
        }
    }
    pub fn requires_projection_consent(&self) -> bool {
        self.deleted != 0
            || self.nonplayable != 0
            || self.omitted_annotation_items != 0
            || self.unresolved_attachments != 0
            || self.relocated_text != 0
            || self.language_labels_omitted != 0
            || self.symbol_roles_omitted != 0
            || self.decoding_fallback != 0
            || self.metadata_incomplete_records != 0
            || self.unspecified_coverage_records != 0
            || self.archive_asset_members != 0
    }
}
fn cb_read(
    path: &Path,
    expected: Format,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    f: &mut impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    use cbvault::{
        bridge::{Database, Generation},
        logical::{NativeRecordReader, record_kind},
    };
    let db = Database::open(path).map_err(native)?;
    let correct = match expected {
        Format::ChessBase => db.generation() == Generation::Classic,
        Format::ChessBase2 => db.generation() == Generation::TwoCbh,
        Format::ChessBaseArchive => {
            matches!(db.generation(), Generation::Classic | Generation::TwoCbh)
        }
        _ => false,
    };
    if !correct {
        return Err(NativeError::Invalid(
            "ChessBase generation does not match selected format".into(),
        ));
    }
    let mut reader = NativeRecordReader::new(&db);
    for slot in 1..=db.records() {
        cancel.check()?;
        let h = db.header_ref(slot).map_err(native)?;
        if h.is_deleted() {
            coverage.slots += 1;
            coverage.deleted += 1;
            continue;
        }
        if !matches!(record_kind(&h), RecordKind::Game | RecordKind::Analysis) {
            coverage.slots += 1;
            coverage.nonplayable += 1;
            continue;
        }
        let r = reader.read(GameId(u64::from(slot)), cancel)?;
        coverage.playable(&r.record);
        coverage.observe(r.coverage.summary());
        for (code, n) in r.coverage.unsupported_codes {
            *coverage
                .unsupported_annotation_codes
                .entry(code)
                .or_default() += n;
        }
        f(r.record)?;
    }
    Ok(())
}
// CBVault currently decodes a whole member to a Vec. These are deliberate
// application bounds, not a universal archive support claim. For very large
// archives use an independently extracted family with the native reader.
const ARCHIVE_MEMBER_MAX: u64 = 64 * 1024 * 1024;
const ARCHIVE_TOTAL_MAX: u64 = 512 * 1024 * 1024;
fn archive_read(
    path: &Path,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    f: &mut impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    use cbvault_format::archive::{Archive, codec::Scratch};
    cancel.check()?;
    let a = Archive::open(path).map_err(native)?;
    if a.is_encrypted() {
        return Err(NativeError::Unsupported(
            "password-protected ChessBase archive",
        ));
    }
    if a.list().len() > 4096 {
        return Err(NativeError::ResourceLimit);
    }
    let mut total = 0u64;
    let mut names = HashSet::new();
    let mut header = None;
    for m in a.list() {
        cancel.check()?;
        if m.size() > ARCHIVE_MEMBER_MAX || m.packed() > ARCHIVE_MEMBER_MAX {
            return Err(NativeError::ResourceLimit);
        }
        total = total
            .checked_add(m.size())
            .ok_or(NativeError::ResourceLimit)?;
        if total > ARCHIVE_TOTAL_MAX {
            return Err(NativeError::ResourceLimit);
        }
        let rel = m
            .relative_path()
            .ok_or_else(|| NativeError::Invalid("unsafe ChessBase archive member name".into()))?;
        if !names.insert(rel.to_string_lossy().to_lowercase()) {
            return Err(NativeError::Invalid("duplicate archive member path".into()));
        }
        if rel
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cbh") || e.eq_ignore_ascii_case("2cbh"))
        {
            if header.replace(rel).is_some() {
                return Err(NativeError::Unsupported(
                    "archive containing multiple ChessBase databases",
                ));
            }
        }
        coverage.archive_members += 1;
        coverage.archive_asset_members += u64::from(m.is_asset());
    }
    let header = header.ok_or(NativeError::Unsupported(
        "archive without a ChessBase game database",
    ))?;
    let temp = tempfile::Builder::new()
        .prefix("plybridge-archive-")
        .tempdir()
        .map_err(native)?;
    let mut out = Vec::new();
    let mut scratch =
        Scratch::with_limits(ARCHIVE_MEMBER_MAX as usize, ARCHIVE_MEMBER_MAX as usize);
    for m in a.list() {
        cancel.check()?;
        out.clear();
        scratch.clear();
        a.decode_into(m, &mut out, &mut scratch).map_err(native)?;
        if out.len() as u64 != m.size() {
            return Err(NativeError::Corrupt("archive member size differs".into()));
        }
        a.write(temp.path(), m, &out).map_err(native)?;
    }
    cancel.check()?;
    cb_read(
        &temp.path().join(header),
        Format::ChessBaseArchive,
        cancel,
        coverage,
        f,
    )
}
fn scid_read(
    path: &Path,
    expected: Format,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    f: &mut impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    use scidvault::{Database, Family, Options, Scratch};
    let db = Database::open(path, Options::default(), cancel)?;
    let correct = matches!(
        (expected, db.family()),
        (Format::Scid3, Family::Si3) | (Format::Scid4, Family::Si4) | (Format::Scid5, Family::Si5)
    );
    if !correct {
        return Err(NativeError::Invalid(
            "SCID generation does not match selected format".into(),
        ));
    }
    db.read(cancel, |s| {
        let mut scratch = Scratch::default();
        let mut req = PageRequest::new(512).map_err(native)?;
        let mut last_id = None;
        loop {
            cancel.check()?;
            let page = s.browse_selected(Eligibility::Games, StateSelection::Any, &req)?;
            if page.ids.is_empty() && page.next.is_some() {
                return Err(NativeError::Corrupt(
                    "SCID pagination made no progress".into(),
                ));
            }
            for id in page.ids {
                cancel.check()?;
                if last_id.is_some_and(|prev| id.0 <= prev) {
                    return Err(NativeError::Corrupt(
                        "SCID unordered source identities".into(),
                    ));
                }
                last_id = Some(id.0);
                let identity = s.record_identity(id)?;
                if identity.state != RecordState::Active {
                    coverage.slots += 1;
                    coverage.deleted += 1;
                    continue;
                }
                let r = s.read_record(id, &mut scratch)?;
                if r.state != RecordState::Active {
                    return Err(NativeError::Corrupt(
                        "SCID lifecycle changed while reading".into(),
                    ));
                }
                coverage.playable(&r.record);
                coverage.observe(r.coverage.summary());
                f(r.record)?;
            }
            if let Some(cursor) = page.next {
                req = PageRequest::new(512).map_err(native)?.after(cursor);
            } else {
                break;
            }
        }
        Ok(())
    })
}
pub(crate) fn visit_native(
    path: &Path,
    format: Format,
    cancel: &Cancel,
    coverage: &mut SourceCoverage,
    mut f: impl FnMut(PlayableRecord) -> NativeResult<()>,
) -> NativeResult<()> {
    match format {
        Format::ChessBase | Format::ChessBase2 => cb_read(path, format, cancel, coverage, &mut f),
        Format::ChessBaseArchive => archive_read(path, cancel, coverage, &mut f),
        Format::Scid3 | Format::Scid4 | Format::Scid5 => {
            scid_read(path, format, cancel, coverage, &mut f)
        }
        _ => Err(NativeError::Unsupported("not a native source adapter")),
    }
}
