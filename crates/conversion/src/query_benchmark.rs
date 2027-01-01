//! Representative native query workloads measured only after full streamed
//! correctness admission. No independent database or persistent query model.
use crate::{
    Cancel, Failure, Format, NativeError, Phase, Progress, Result, SourceCoverage, fail, native,
    open_read, visit_accounted,
};
use chessdb::{
    MoveNumbering,
    query::{
        BoardAtom, Cancellation, Count, Eligibility, ExactPosition, ExplorerStats, Expr, Fact,
        MaterialCondition, MetadataAtom, NumberField, PageRequest, PositionSearch, Query,
        QueryPages, RecordAtom, SideMaterial, TextField, VariationScope, Window,
    },
    read::{ClassifiedError, Database, ErrorKind, OpeningRows, OpeningStatistics, SearchCount},
    record::records::PlayableRecord,
    text::{Needle, TextMatch, fold_into},
};
use gigachess::{Board, Color, Move, Role};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, time::Instant};

const DEFAULT_FEN: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
const MAX_DISPOSABLE_PGN_BYTES: u64 = 64 * 1024 * 1024;
const PAGE: usize = 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryBenchmarkConfig {
    /// Folded exact name, either colour; absent selects the first previewed game name.
    pub player: Option<String>,
    pub since_year: u16,
    pub position_fen: String,
    pub page_size: usize,
    /// Full membership admission stops before native pagination if the oracle
    /// exceeds this limit. Such workloads have no measured/ranked result.
    pub membership_limit: u64,
    pub runs: usize,
}
impl Default for QueryBenchmarkConfig {
    fn default() -> Self {
        Self {
            player: None,
            since_year: 2000,
            position_fen: DEFAULT_FEN.into(),
            page_size: 50,
            membership_limit: 100_000,
            runs: 3,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryBenchTrial {
    pub count_or_statistics_seconds: f64,
    pub first_page_seconds: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryBenchCase {
    pub operation: String,
    pub status: crate::BenchmarkStatus,
    pub reason: Option<String>,
    pub expected_count: Option<u64>,
    pub observed_count: Option<u64>,
    pub expected_membership_sha256: Option<String>,
    pub observed_membership_sha256: Option<String>,
    /// Comparable only after independent strict logical sequence equivalence.
    pub verified_sequence_membership_sha256: Option<String>,
    pub full_membership_verified: bool,
    pub first_page_rows: usize,
    /// Explorer buckets include count, score partition and both rating
    /// sums/counts; exact equality is required, not just total game count.
    pub explorer_buckets: Option<usize>,
    pub expected_explorer_sha256: Option<String>,
    pub observed_explorer_sha256: Option<String>,
    /// Indexed PGN treats * as Unfinished; strict interchange treats it as Missing.
    pub pgn_native_star_result_count: u64,
    pub full_verification_seconds: Option<f64>,
    pub trials: Vec<QueryBenchTrial>,
    pub median_count_or_statistics_seconds: Option<f64>,
    pub median_first_page_seconds: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryBenchmarkReport {
    pub schema_version: u32,
    pub driver: crate::Driver,
    pub config: QueryBenchmarkConfig,
    pub source_coverage: SourceCoverage,
    pub oracle_seconds: f64,
    pub preparation_seconds: Option<f64>,
    pub preparation: String,
    pub disposable_index_bytes: Option<u64>,
    pub disposable_peak_scratch_bytes: Option<u64>,
    pub methodology: String,
    pub membership_digest_schema: String,
    pub cases: Vec<QueryBenchCase>,
}

#[derive(Clone, Copy)]
enum Kind {
    Player,
    Year,
    Position,
    Material,
    Combined,
    Explorer,
}
struct Case {
    name: &'static str,
    kind: Kind,
    query: Query,
    oracle: MemberAccumulator,
    sequence: MemberAccumulator,
    explorer: BTreeMap<Option<u16>, ExplorerStats>,
    oracle_failure: Option<CaseError>,
    pgn_native_star_result_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Member {
    id: u64,
    occurrence: Option<(u32, Option<u16>)>,
}
struct MemberAccumulator {
    count: u64,
    last: Option<u64>,
    first: Vec<Member>,
    hash: Sha256,
    page_size: usize,
}
impl MemberAccumulator {
    fn new(page_size: usize) -> Self {
        Self {
            count: 0,
            last: None,
            first: vec![],
            hash: Sha256::new(),
            page_size,
        }
    }
    fn add(&mut self, m: Member) -> std::result::Result<(), NativeError> {
        if self.last.is_some_and(|last| m.id <= last) {
            return Err(NativeError::Corrupt(
                "Duplicate or unordered query member identity".into(),
            ));
        }
        self.last = Some(m.id);
        self.count = self
            .count
            .checked_add(1)
            .ok_or(NativeError::ResourceLimit)?;
        self.hash.update(m.id.to_le_bytes());
        if let Some((ply, next)) = m.occurrence {
            self.hash.update(ply.to_le_bytes());
            self.hash.update([u8::from(next.is_some())]);
            self.hash.update(next.unwrap_or_default().to_le_bytes());
        }
        if self.first.len() < self.page_size {
            self.first.push(m);
        }
        Ok(())
    }
    fn digest(&self) -> String {
        format!("{:x}", self.hash.clone().finalize())
    }
}

fn build_cases(config: &QueryBenchmarkConfig, target: &ExactPosition) -> Result<Vec<Case>> {
    fn metadata(atom: MetadataAtom) -> Expr<RecordAtom> {
        Expr::atom(RecordAtom::Metadata(atom))
    }
    let window = Window::new(
        1,
        u16::MAX,
        1,
        MoveNumbering::Relative,
        VariationScope::Mainline,
    )
    .map_err(native)?;
    let position = Expr::atom(RecordAtom::Exists(
        PositionSearch::new(Expr::atom(BoardAtom::Exact(target.clone())), window)
            .map_err(native)?,
    ));
    let queens = SideMaterial {
        queens: Some(Count::exactly(0)),
        ..SideMaterial::default()
    };
    let material = MaterialCondition {
        white: queens,
        black: queens,
        ..MaterialCondition::default()
    };
    let material = Expr::atom(RecordAtom::Exists(
        PositionSearch::new(Expr::atom(BoardAtom::Material(material)), window).map_err(native)?,
    ));
    let player = config.player.as_ref().map(|name| {
        let atom = |field| {
            metadata(MetadataAtom::Text {
                field,
                mode: TextMatch::Exact,
                value: name.clone(),
            })
        };
        atom(TextField::White).or(atom(TextField::Black))
    });
    let mut cases = vec![];
    let mut push = |name, kind, expr| {
        cases.push(Case {
            name,
            kind,
            query: Query::new(expr).with_eligibility(Eligibility::Games),
            oracle: MemberAccumulator::new(config.page_size),
            sequence: MemberAccumulator::new(0),
            explorer: BTreeMap::new(),
            oracle_failure: None,
            pgn_native_star_result_count: 0,
        });
    };
    if let Some(player) = player.clone() {
        push(
            "Player (either colour, folded exact name)",
            Kind::Player,
            player,
        );
    }
    push(
        "Year at or after given year",
        Kind::Year,
        metadata(MetadataAtom::Number {
            field: NumberField::Year,
            min: Some(config.since_year.into()),
            max: None,
        }),
    );
    push(
        "Exact position (mainline)",
        Kind::Position,
        position.clone(),
    );
    push(
        "Queenless material (both sides, mainline)",
        Kind::Material,
        material,
    );
    if let Some(player) = player {
        push(
            "Player AND exact position",
            Kind::Combined,
            player.and(position),
        );
    }
    push(
        "Opening explorer (first mainline occurrence)",
        Kind::Explorer,
        Expr::True,
    );
    for c in &cases {
        c.query.validate().map_err(native)?;
    }
    Ok(cases)
}

fn player_matches(
    record: &PlayableRecord,
    needle: &Needle,
) -> std::result::Result<bool, NativeError> {
    use chessdb::metadata::MetadataView;
    let mut matches = false;
    // Evaluate both fields independently; undecodable required facts are not false.
    for field in [TextField::White, TextField::Black] {
        match record.text(field) {
            Fact::Value(name) => {
                let mut folded = String::new();
                fold_into(name, &mut folded);
                matches |= needle.matches_folded(&folded);
            }
            Fact::Missing => {}
            Fact::Undecodable => {
                return Err(NativeError::Corrupt("Undecodable player name".into()));
            }
            Fact::Unsupported => {
                return Err(NativeError::Unsupported("Player name not representable"));
            }
        }
    }
    Ok(matches)
}
fn year_matches(record: &PlayableRecord, minimum: u16) -> std::result::Result<bool, NativeError> {
    use chessdb::metadata::MetadataView;
    match record.number(NumberField::Year) {
        Fact::Value(year) => Ok(year >= u32::from(minimum)),
        Fact::Missing => Ok(false),
        Fact::Undecodable => Err(NativeError::Corrupt("Undecodable year".into())),
        Fact::Unsupported => Err(NativeError::Unsupported("Year not representable")),
    }
}

/// Independent query evaluator over the complete owned record. Replay the
/// canonical moves with checked GigaChess operations, never query/index APIs.
/// The material oracle directly counts queens instead of using the driver's
/// material matcher. Replay all mainline moves even after a match.
type Occurrence = (u32, Option<u16>);
fn replay(
    record: &PlayableRecord,
    target: &ExactPosition,
    cancel: &Cancel,
) -> std::result::Result<(bool, bool, Option<Occurrence>), NativeError> {
    let mut board: Board = record.game.start.board()?;
    let black_start = usize::from(board.turn() == Color::Black);
    let mut material = false;
    let mut position = false;
    let mut occurrence = None;
    let line = &record.game.line.moves;
    let mut observe = |board: &Board, ply: usize| -> std::result::Result<(), NativeError> {
        let relative_move = if ply == 0 {
            1
        } else {
            1 + (ply - 1 + black_start) / 2
        };
        let exact = target.holds(board);
        if relative_move <= usize::from(u16::MAX) {
            material |= board.piece_bb(Color::White, Role::Queen) == 0
                && board.piece_bb(Color::Black, Role::Queen) == 0;
            position |= exact;
        }
        if occurrence.is_none() && exact {
            occurrence = Some((
                u32::try_from(ply).map_err(|_| NativeError::ResourceLimit)?,
                line.get(ply).map(|n| n.word),
            ));
        }
        Ok(())
    };
    observe(&board, 0)?;
    for (index, node) in line.iter().enumerate() {
        cancel.check()?;
        board.play(Move::from_word(node.word)).map_err(|_| {
            NativeError::Corrupt("Illegal logical mainline during query oracle replay".into())
        })?;
        observe(&board, index + 1)?;
    }
    Ok((material, position, occurrence))
}

fn build_oracle(
    path: &Path,
    format: Format,
    config: &QueryBenchmarkConfig,
    target: &ExactPosition,
    cases: &mut [Case],
    cancel: &Cancel,
    progress: &mut impl FnMut(Progress),
) -> Result<SourceCoverage> {
    let needle = config
        .player
        .as_deref()
        .and_then(|s| Needle::new(s, TextMatch::Exact));
    let mut coverage = SourceCoverage::default();
    let mut ordinal = 0u64;
    let mut last_id = None;
    visit_accounted(path, format, cancel, &mut coverage, |mut record| {
        cancel.check()?;
        let id = if format == Format::Pgn {
            // Streaming interchange identities are 1-based; the indexed PGN
            // driver's documented source record IDs are zero-based.
            if record.game.header.id.0
                != ordinal.checked_add(1).ok_or(NativeError::ResourceLimit)?
            {
                return Err(NativeError::Corrupt(
                    "Nonsequential PGN source identity".into(),
                ));
            }
            ordinal
        } else {
            record.game.header.id.0
        };
        ordinal = ordinal.checked_add(1).ok_or(NativeError::ResourceLimit)?;
        if last_id.is_some_and(|last| id <= last) {
            return Err(NativeError::Corrupt(
                "Unordered source identities in query oracle".into(),
            ));
        }
        last_id = Some(id);
        if record.attributes.kind != chessdb::query::RecordKind::Game {
            return Ok(());
        }
        if ordinal.is_multiple_of(4096) {
            progress(Progress {
                phase: Phase::Verifying,
                total_records: None,
                records: ordinal,
            });
        }
        let player = match &needle {
            Some(n) => player_matches(&record, n).map_err(classified),
            None => Ok(false),
        };
        let year = year_matches(&record, config.since_year).map_err(classified);
        let (material, position, occurrence) = replay(&record, target, cancel)?;
        for c in cases.iter_mut() {
            if c.oracle_failure.is_some() {
                continue;
            }
            let matches = match c.kind {
                Kind::Player => player.clone(),
                Kind::Year => year.clone(),
                Kind::Position => Ok(position),
                Kind::Material => Ok(material),
                Kind::Combined => player.clone().map(|p| p && position),
                Kind::Explorer => Ok(occurrence.is_some()),
            };
            let matches = match matches {
                Ok(m) => m,
                Err(e) => {
                    c.oracle_failure = Some(e);
                    continue;
                }
            };
            if matches {
                let position = if matches!(c.kind, Kind::Explorer) {
                    occurrence
                } else {
                    None
                };
                c.oracle.add(Member {
                    id,
                    occurrence: position,
                })?;
                // Digest ordinal (zero-based playable stream sequence) only
                // for comparison after a separate strict conversion identity
                // receipt establishes the same ordered logical records.
                c.sequence.add(Member {
                    id: ordinal - 1,
                    occurrence: position,
                })?;

                if let Some((_, next)) = position {
                    // Released PgnVault indexed query records treat a valid
                    // PGN '*' termination as unfinished. PlyByte strict
                    // interchange maps the same token to missing. This is an
                    // explicit source-driver semantic distinction; never
                    // normalize the aggregate digest across formats.
                    if format == Format::Pgn && record.game.header.result == Fact::Missing {
                        c.pgn_native_star_result_count = c
                            .pgn_native_star_result_count
                            .checked_add(1)
                            .ok_or(NativeError::ResourceLimit)?;
                        record.game.header.result = Fact::Value(chessdb::query::Score::Unfinished);
                    }
                    if let Err(e) = c.explorer.entry(next).or_default().observe(&record) {
                        c.oracle_failure = Some(classified(e));
                    }
                }
            }
        }
        Ok(())
    })?;
    Ok(coverage)
}

type SessionResult<T> = std::result::Result<T, CaseError>;
#[derive(Clone)]
struct CaseError {
    unavailable: bool,
    cancelled: bool,
    reason: String,
}
fn classified(e: impl ClassifiedError) -> CaseError {
    CaseError {
        unavailable: matches!(
            e.kind(),
            ErrorKind::Unsupported | ErrorKind::Unavailable | ErrorKind::ResourceLimit
        ),
        cancelled: e.kind() == ErrorKind::Cancelled,
        reason: e.to_string(),
    }
}
fn mismatch(reason: impl Into<String>) -> CaseError {
    CaseError {
        unavailable: false,
        cancelled: false,
        reason: reason.into(),
    }
}

fn page_members<S: QueryPages + OpeningRows>(
    session: &S,
    c: &Case,
    target: &ExactPosition,
    request: &PageRequest,
    cancel: &Cancel,
) -> SessionResult<(Vec<Member>, Option<chessdb::query::Cursor>)> {
    let is_cancelled = || cancel.check().is_err();
    if matches!(c.kind, Kind::Explorer) {
        let rows = session
            .opening_rows(&c.query, target, request)
            .map_err(classified)?;
        if rows.snapshot != session.snapshot()
            || rows.page.ids.len() != rows.rows.len()
            || rows
                .page
                .ids
                .iter()
                .zip(&rows.rows)
                .any(|(id, row)| *id != row.id)
        {
            return Err(mismatch(
                "Opening page identities differ from continuation rows",
            ));
        }
        Ok((
            rows.rows
                .into_iter()
                .map(|row| Member {
                    id: row.id.0,
                    occurrence: Some((row.ply, row.next)),
                })
                .collect(),
            rows.page.next,
        ))
    } else {
        let page = session
            .page(&c.query, request, Cancellation(Some(&is_cancelled)))
            .map_err(classified)?;
        Ok((
            page.ids
                .into_iter()
                .map(|id| Member {
                    id: id.0,
                    occurrence: None,
                })
                .collect(),
            page.next,
        ))
    }
}
fn full_membership<S: QueryPages + OpeningRows>(
    session: &S,
    c: &Case,
    target: &ExactPosition,
    cancel: &Cancel,
) -> SessionResult<MemberAccumulator> {
    let mut members = MemberAccumulator::new(c.oracle.page_size);
    let mut request = PageRequest::new(PAGE).map_err(classified)?;
    loop {
        cancel.check().map_err(classified)?;
        let (rows, next) = page_members(session, c, target, &request, cancel)?;
        if rows.len() > PAGE || (next.is_some() && rows.len() != PAGE) {
            return Err(mismatch("Invalid full-membership page size"));
        }
        for row in rows {
            members.add(row).map_err(classified)?;
        }
        if members.count > c.oracle.count {
            return Err(mismatch(
                "Native membership exceeds independently expected count",
            ));
        }
        if let Some(cursor) = next {
            if members.count == c.oracle.count {
                return Err(mismatch("Native cursor continues past expected membership"));
            }
            request = PageRequest::new(PAGE).map_err(classified)?.after(cursor);
        } else {
            break;
        }
    }
    Ok(members)
}
fn explorer_digest(buckets: &BTreeMap<Option<u16>, ExplorerStats>) -> String {
    let mut sha = Sha256::new();
    for (word, stats) in buckets {
        sha.update([u8::from(word.is_some())]);
        sha.update(word.unwrap_or_default().to_le_bytes());
        for n in [
            stats.count,
            stats.white_wins,
            stats.black_wins,
            stats.draws,
            stats.both_lost,
            stats.unfinished,
            stats.unscored,
            stats.rating_sum[0],
            stats.rating_sum[1],
            stats.rating_count[0],
            stats.rating_count[1],
        ] {
            sha.update(n.to_le_bytes());
        }
    }
    format!("{:x}", sha.finalize())
}
fn measure<S: SearchCount + QueryPages + OpeningStatistics + OpeningRows>(
    session: &S,
    c: &Case,
    target: &ExactPosition,
    cancel: &Cancel,
) -> SessionResult<(QueryBenchTrial, u64, Option<String>)> {
    cancel.check().map_err(classified)?;
    let t = Instant::now();
    let count = if matches!(c.kind, Kind::Explorer) {
        let stats = session
            .opening_statistics(&c.query, target)
            .map_err(classified)?;
        let elapsed = t.elapsed().as_secs_f64();
        if !stats.matches(session.snapshot(), &c.query, target)
            || stats.continuations != c.explorer
            || stats.total != c.oracle.count
        {
            return Err(mismatch(format!(
                "Explorer mismatch: snapshot/selection/target matched {}; totals expected {} / actual {}; aggregate SHA256 expected {} / actual {}",
                stats.matches(session.snapshot(), &c.query, target),
                c.oracle.count,
                stats.total,
                explorer_digest(&c.explorer),
                explorer_digest(&stats.continuations)
            )));
        }
        (
            stats.total,
            elapsed,
            Some(explorer_digest(&stats.continuations)),
        )
    } else {
        let count = session.query_count(&c.query).map_err(classified)?;
        (count, t.elapsed().as_secs_f64(), None)
    };
    if count.0 != c.oracle.count {
        return Err(mismatch(format!(
            "Count mismatch: expected {}, got {}",
            c.oracle.count, count.0
        )));
    }
    let request = PageRequest::new(c.oracle.page_size).map_err(classified)?;
    let t = Instant::now();
    let (first, next) = page_members(session, c, target, &request, cancel)?;
    let first_page_seconds = t.elapsed().as_secs_f64();
    if first != c.oracle.first || next.is_some() != (c.oracle.count > first.len() as u64) {
        return Err(mismatch(
            "First-page identities, continuation or continuation-cursor mismatch",
        ));
    }
    Ok((
        QueryBenchTrial {
            count_or_statistics_seconds: count.1,
            first_page_seconds,
        },
        count.0,
        count.2,
    ))
}
fn median(times: impl Iterator<Item = f64>) -> Option<f64> {
    let mut t: Vec<_> = times.collect();
    if t.is_empty() {
        return None;
    }
    t.sort_by(f64::total_cmp);
    let mid = t.len() / 2;
    Some(if t.len().is_multiple_of(2) {
        (t[mid - 1] + t[mid]) / 2.
    } else {
        t[mid]
    })
}
fn initial_case(c: &Case) -> QueryBenchCase {
    let ready = c.oracle_failure.is_none();
    QueryBenchCase {
        operation: c.name.into(),
        status: if c.oracle_failure.as_ref().is_some_and(|e| !e.unavailable) {
            crate::BenchmarkStatus::Invalid
        } else {
            crate::BenchmarkStatus::Unavailable
        },
        reason: c
            .oracle_failure
            .as_ref()
            .map(|e| format!("Oracle unavailable: {}", e.reason)),
        expected_count: ready.then_some(c.oracle.count),
        observed_count: None,
        expected_membership_sha256: ready.then(|| c.oracle.digest()),
        observed_membership_sha256: None,
        verified_sequence_membership_sha256: None,
        full_membership_verified: false,
        first_page_rows: if ready { c.oracle.first.len() } else { 0 },
        explorer_buckets: (ready && matches!(c.kind, Kind::Explorer)).then_some(c.explorer.len()),
        expected_explorer_sha256: (ready && matches!(c.kind, Kind::Explorer))
            .then(|| explorer_digest(&c.explorer)),
        observed_explorer_sha256: None,
        pgn_native_star_result_count: c.pgn_native_star_result_count,
        full_verification_seconds: None,
        trials: vec![],
        median_count_or_statistics_seconds: None,
        median_first_page_seconds: None,
    }
}
fn run_session<S: SearchCount + QueryPages + OpeningStatistics + OpeningRows>(
    session: &S,
    cases: &[Case],
    config: &QueryBenchmarkConfig,
    target: &ExactPosition,
    cancel: &Cancel,
) -> Result<Vec<QueryBenchCase>> {
    let mut reports: Vec<_> = cases.iter().map(initial_case).collect();
    // Admit every case independently; an unsupported driver capability is N/A,
    // not a failed result and never gets a time or speed ranking.
    for (c, r) in cases.iter().zip(&mut reports) {
        cancel.check()?;
        if c.oracle_failure.is_some() {
            continue;
        }
        if c.oracle.count > config.membership_limit {
            r.reason = Some(format!(
                "Expected membership exceeds explicit {}-record verification limit; increase it to qualify this workload",
                config.membership_limit
            ));
            continue;
        }
        let t = Instant::now();
        match full_membership(session, c, target, cancel) {
            Ok(p) => {
                r.full_verification_seconds = Some(t.elapsed().as_secs_f64());
                r.observed_count = Some(p.count);
                r.observed_membership_sha256 = Some(p.digest());
                if p.count != c.oracle.count
                    || p.digest() != c.oracle.digest()
                    || p.first != c.oracle.first
                {
                    r.status = crate::BenchmarkStatus::Invalid;
                    r.reason = Some(
                        "Full native membership/occurrence digest differs from streamed oracle"
                            .into(),
                    );
                } else {
                    r.status = crate::BenchmarkStatus::Valid;
                    r.full_membership_verified = true;
                }
            }
            Err(e) => set_error(r, e)?,
        }
    }
    // Interleave cases in forward/reverse order and run one warm-up per case.
    // All preparation and full verification are separate from service calls.
    for run in 0..=config.runs {
        for j in 0..cases.len() {
            let index = if run % 2 == 0 { j } else { cases.len() - 1 - j };
            let (c, r) = (&cases[index], &mut reports[index]);
            if r.status != crate::BenchmarkStatus::Valid {
                continue;
            }
            match measure(session, c, target, cancel) {
                Ok((trial, count, explorer)) => {
                    r.observed_count = Some(count);
                    r.observed_explorer_sha256 = explorer;
                    if run != 0 {
                        r.trials.push(trial);
                    }
                }
                Err(e) => set_error(r, e)?,
            }
        }
    }
    // Recheck membership on the same handle after all timed calls, rather than
    // treating matching counts as proof of unchanged membership.
    for (c, r) in cases.iter().zip(&mut reports) {
        if r.status != crate::BenchmarkStatus::Valid {
            continue;
        }
        let t = Instant::now();
        match full_membership(session, c, target, cancel) {
            Ok(p) => {
                r.full_verification_seconds = Some(
                    r.full_verification_seconds.unwrap_or_default() + t.elapsed().as_secs_f64(),
                );
                if p.count != c.oracle.count
                    || p.digest() != c.oracle.digest()
                    || p.first != c.oracle.first
                {
                    set_error(r, mismatch("Full membership changed after timed trials"))?;
                } else {
                    r.verified_sequence_membership_sha256 = Some(c.sequence.digest());
                    r.median_count_or_statistics_seconds =
                        median(r.trials.iter().map(|t| t.count_or_statistics_seconds));
                    r.median_first_page_seconds =
                        median(r.trials.iter().map(|t| t.first_page_seconds));
                }
            }
            Err(e) => set_error(r, e)?,
        }
    }
    Ok(reports)
}
fn set_error(r: &mut QueryBenchCase, e: CaseError) -> Result<()> {
    if e.cancelled {
        return Err(Failure {
            message: e.reason,
            cancelled: true,
        });
    }
    r.status = if e.unavailable {
        crate::BenchmarkStatus::Unavailable
    } else {
        crate::BenchmarkStatus::Invalid
    };
    r.reason = Some(e.reason);
    r.full_membership_verified = false;
    r.verified_sequence_membership_sha256 = None;
    r.trials.clear();
    r.median_count_or_statistics_seconds = None;
    r.median_first_page_seconds = None;
    Ok(())
}
fn run_db<D: Database + 'static>(
    db: &D,
    cases: &[Case],
    config: &QueryBenchmarkConfig,
    target: &ExactPosition,
    cancel: &Cancel,
) -> Result<Vec<QueryBenchCase>>
where
    for<'a> D::Session<'a>: SearchCount + QueryPages + OpeningStatistics + OpeningRows,
{
    db.read(cancel, |session| {
        Ok(run_session(session, cases, config, target, cancel))
    })
    .map_err(|e| Failure {
        message: e.to_string(),
        cancelled: e.kind() == ErrorKind::Cancelled,
    })?
}
fn unavailable(cases: &[Case], reason: &str) -> Vec<QueryBenchCase> {
    cases
        .iter()
        .map(|c| {
            let mut r = initial_case(c);
            if r.reason.is_none() {
                r.reason = Some(reason.into());
            }
            r
        })
        .collect()
}

pub fn benchmark_queries(
    path: &Path,
    format: Format,
    config: QueryBenchmarkConfig,
    cancel: &Cancel,
    progress: impl FnMut(Progress),
) -> Result<QueryBenchmarkReport> {
    benchmark_queries_in(path, format, config, cancel, progress, None, true)
}

/// Suite owns the scratch tree and fixes one query configuration before
/// invoking any lane. All temporary PGN postings and index bytes fall under
/// its monitor; never silently choose another player's name for another lane.
pub(crate) fn benchmark_queries_in(
    path: &Path,
    format: Format,
    mut config: QueryBenchmarkConfig,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
    scratch_parent: Option<&Path>,
    select_default_player: bool,
) -> Result<QueryBenchmarkReport> {
    cancel.check()?;
    if !(1..=9).contains(&config.runs)
        || !(1..=1000).contains(&config.page_size)
        || !(1..=10_000_000).contains(&config.membership_limit)
        || config.since_year == 0
        || config.since_year > 9999
    {
        return Err(fail(
            "Query trials 1..9, page size 1..1000, membership limit 1..10000000, year 1..9999",
        ));
    }
    if config
        .player
        .as_ref()
        .is_some_and(|n| n.len() > 16384 || Needle::new(n, TextMatch::Exact).is_none())
    {
        return Err(fail("Player name must be nonblank and at most 16 KiB"));
    }
    if select_default_player && config.player.is_none() {
        // Auto-select one concrete player before the oracle, never change the
        // query midway through the stream. Empty/unnamed sources omit this case.
        config.player = crate::inspect(path, format, 1, cancel)?
            .preview
            .into_iter()
            .find_map(|p| p.white.or(p.black))
            .filter(|n| Needle::new(n, TextMatch::Exact).is_some());
    }
    let board = gigachess::fen::parse_fen(&config.position_fen)
        .map_err(|e| fail(format!("Invalid benchmark FEN: {e:?}")))?;
    let target = ExactPosition::from_board(&board);
    let mut cases = build_cases(&config, &target)?;
    let t = Instant::now();
    let coverage = build_oracle(
        path,
        format,
        &config,
        &target,
        &mut cases,
        cancel,
        &mut progress,
    )?;
    let oracle_seconds = t.elapsed().as_secs_f64();
    let preparation_start = Instant::now();
    let mut preparation_seconds = None;
    let mut disposable_index_bytes = None;
    let mut disposable_peak_scratch_bytes = None;
    let preparation: String;
    let mut reports = match format {
        Format::Pgn if path.metadata()?.len() > MAX_DISPOSABLE_PGN_BYTES => {
            preparation =
                "Disposable PGN index input exceeds the current explicit 64 MiB application limit"
                    .into();
            unavailable(&cases, &preparation)
        }
        Format::Pgn => {
            use pgnvault::driver::disk_index::{DiskIndexConfig, DiskIndexedPgnDatabase};
            let mut builder = tempfile::Builder::new();
            builder.prefix("plybridge-query-index-");
            let scratch = match scratch_parent {
                Some(parent) => builder.tempdir_in(parent)?,
                None => builder.tempdir()?,
            };
            let cfg = DiskIndexConfig {
                scratch_dir: Some(scratch.path().to_path_buf()),
                ..Default::default()
            };
            let sidecar = scratch.path().join("fixture.pvidx");
            let (db, stats) = DiskIndexedPgnDatabase::open_or_build(path, &sidecar, &cfg, cancel)
                .map_err(|e| Failure {
                message: e.to_string(),
                cancelled: cancel.check().is_err(),
            })?;
            let stat = stats.ok_or_else(|| fail("Expected fresh disposable PGN index build"))?;
            disposable_index_bytes = Some(stat.index_bytes);
            disposable_peak_scratch_bytes = Some(stat.peak_scratch_bytes);
            preparation_seconds = Some(preparation_start.elapsed().as_secs_f64());
            preparation="Fresh disposable PgnVault disk index (24 indexed mainline plies, exact fallback; default hot-tree threshold 32) + validated open; no original sidecar written".into();
            run_db(&db, &cases, &config, &target, cancel)?
        }
        Format::PlyByte => {
            let db = open_read(path)?;
            preparation_seconds = Some(preparation_start.elapsed().as_secs_f64());
            preparation="Fresh read-only native handle using existing database indexes; prior import/index construction not included".into();
            let r = run_db(&db, &cases, &config, &target, cancel);
            db.close();
            r?
        }
        Format::ChessBase | Format::ChessBase2 => {
            let db = cbvault::bridge::Database::open(path).map_err(native)?;
            preparation_seconds = Some(preparation_start.elapsed().as_secs_f64());
            preparation =
                "Fresh native ChessBase read handle; built-in default query planner".into();
            run_db(&db, &cases, &config, &target, cancel)?
        }
        Format::Scid3 | Format::Scid4 | Format::Scid5 => {
            let db = scidvault::Database::open(path, scidvault::Options::default(), cancel)?;
            preparation_seconds = Some(preparation_start.elapsed().as_secs_f64());
            preparation = "Fresh native SCID read handle; built-in default query planner".into();
            run_db(&db, &cases, &config, &target, cancel)?
        }
        Format::ChessBaseArchive => {
            preparation="Direct archive query adapter unavailable; separately extract a supported game family".into();
            unavailable(&cases, &preparation)
        }
    };
    // Explicit active-game scope is always narrower than a database including
    // other record kinds, and native projection omissions remain disclosed.
    if coverage.requires_projection_consent() || coverage.analysis > 0 {
        for r in &mut reports {
            if r.status == crate::BenchmarkStatus::Valid {
                r.status = crate::BenchmarkStatus::Scoped;
                r.reason=Some("Verified active playable-game query projection only; other source coverage is disclosed, no complete-source claim".into());
            }
        }
    }
    for r in &mut reports {
        if matches!(
            r.status,
            crate::BenchmarkStatus::Valid | crate::BenchmarkStatus::Scoped
        ) && r.pgn_native_star_result_count > 0
        {
            r.status = crate::BenchmarkStatus::Scoped;
            let notice = format!(
                "Indexed PGN native score semantics count {} '*' results as unfinished; strict interchange uses missing. Explorer aggregate is not equivalent across those policies.",
                r.pgn_native_star_result_count
            );
            r.reason = Some(match r.reason.take() {
                Some(prior) => format!("{prior}. {notice}"),
                None => notice,
            });
        }
    }
    if config.player.is_none() {
        for operation in [
            "Player (either colour, folded exact name)",
            "Player AND exact position",
        ] {
            reports.push(QueryBenchCase {
                operation: operation.into(),
                status: crate::BenchmarkStatus::Unavailable,
                reason: Some(
                    "No named player in the first previewed record; provide a player explicitly"
                        .into(),
                ),
                expected_count: None,
                observed_count: None,
                expected_membership_sha256: None,
                observed_membership_sha256: None,
                verified_sequence_membership_sha256: None,
                full_membership_verified: false,
                first_page_rows: 0,
                explorer_buckets: None,
                expected_explorer_sha256: None,
                observed_explorer_sha256: None,
                pgn_native_star_result_count: 0,
                full_verification_seconds: None,
                trials: vec![],
                median_count_or_statistics_seconds: None,
                median_first_page_seconds: None,
            });
        }
    }
    Ok(QueryBenchmarkReport{
        schema_version:1,driver:format.driver(),config,source_coverage:coverage,oracle_seconds,preparation_seconds,preparation,disposable_index_bytes,disposable_peak_scratch_bytes,
        methodology:"Independent full logical stream oracle followed by fresh native handle (OS cache may be warm), complete ordered membership validation before and after timed calls, one untimed warm-up per case, alternating case order, count or explorer statistics and bounded first ID page timed separately. Relative mainline move window 1..65535 including start for position/material; opening explorer first mainline occurrence including start; active games only. The source must stay immutable. No speed ranking against the untimed oracle or across formats; prior native index construction and reusable query caches differ. No timings for unverified workloads.".into(),
        membership_digest_schema:"plybridge-query-v1-sha256, ordered source-local little-endian u64 IDs (PGN zero-based record ordinal), explorer adds u32 ply, next-present byte, u16 move word; duplicates fail. Not comparable across format identity namespaces. Verified sequence digest uses zero-based playable-stream ordinal in place of ID; compare only after separate strict logical source-order equivalence.".into(),cases:reports})
}

#[cfg(test)]
mod proof_tests {
    use super::*;
    #[test]
    fn digest_distinguishes_equal_counts_and_terminal_continuation() {
        let mut a = MemberAccumulator::new(1);
        let mut b = MemberAccumulator::new(1);
        a.add(Member {
            id: 1,
            occurrence: None,
        })
        .unwrap();
        b.add(Member {
            id: 2,
            occurrence: None,
        })
        .unwrap();
        assert_eq!(a.count, b.count);
        assert_ne!(a.digest(), b.digest());
        assert!(
            a.add(Member {
                id: 1,
                occurrence: None
            })
            .is_err()
        );
        let mut a = MemberAccumulator::new(1);
        let mut b = MemberAccumulator::new(1);
        a.add(Member {
            id: 1,
            occurrence: Some((0, None)),
        })
        .unwrap();
        b.add(Member {
            id: 1,
            occurrence: Some((0, Some(0))),
        })
        .unwrap();
        assert_ne!(a.digest(), b.digest());
        let mut a = BTreeMap::new();
        a.insert(
            None,
            ExplorerStats {
                count: 1,
                white_wins: 1,
                ..Default::default()
            },
        );
        let mut b = BTreeMap::new();
        b.insert(
            None,
            ExplorerStats {
                count: 1,
                black_wins: 1,
                ..Default::default()
            },
        );
        assert_ne!(explorer_digest(&a), explorer_digest(&b));
    }
}
