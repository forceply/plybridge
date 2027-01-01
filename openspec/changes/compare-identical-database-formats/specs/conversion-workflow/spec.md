## ADDED Requirements

### Requirement: Same-corpus cross-format benchmark admission
The application SHALL support an offline comparison of a single selected, independently reopened ordered authored game corpus stored in supported database formats. Actual retained records, scope and complete logical parity SHALL be stated before comparable result ranking.

#### Scenario: Ordered sample and immutable original
- **WHEN** a valid authored PGN and a sample limit are selected
- **THEN** the benchmark SHALL admit only complete checked records in original order, record the actual selected count and digest, independently reopen the generated canonical sample, and leave original source unchanged
- **AND** a smaller source SHALL be reported as its actual count rather than the requested preset.

#### Scenario: Non-equivalent or unsupported target
- **WHEN** a format's writer/reader rejects required authored facts, annotations, record coverage, exact portable content or complete source identity
- **THEN** the lane SHALL be explicitly unavailable or invalid and SHALL NOT be ranked against equivalent lanes
- **AND** the benchmark SHALL NOT silently remove authored data or weaken a conversion's strict verification.

### Requirement: Comparable workflow evidence
Each measured format lane SHALL identify actual complete family bytes, build/preparation cost, full read and representative native query workload semantics separately. Comparative speed ratios SHALL be admitted only for independently verified equal work, not merely equal record counts.

#### Scenario: Equivalent query semantics
- **WHEN** the same configured player, year, material, exact position, combined or opening-explorer query is benchmarked on equivalent format representations
- **THEN** independently verify complete native membership and ordered corpus sequence membership, continuation and statistics evidence where applicable before and after timing
- **AND** disclose actual trial order, timing unit, cache/index state and verification cost; do not equate fresh handle with cold filesystem cache.

#### Scenario: Divergent query or result semantics
- **WHEN** an otherwise admitted lane has different score semantics, unknown coverage, exceeded membership/budget, failed digest, unsupported API or cancelled operation
- **THEN** label that operation scoped, invalid or unavailable with reason; no unjustified fastest assertion or aggregate rank.

### Requirement: Bounded private benchmark workspace
The application SHALL stage benchmark data in a new owned scratch directory with declared record, trial, byte/resource scope and available-space checks. Original inputs SHALL remain read-only; existing parser/writer/durability/verification limits remain enforced.

#### Scenario: User cancellation or resource failure
- **WHEN** a benchmark is cancelled or cannot continue within admitted resource limits
- **THEN** stop bounded work, reap child processes, remove only owned disposable temporary files and disclose interruption and any cleanup failure; do not rank incomplete work. If partial results are retained, clearly identify completed and unmeasured lanes.

#### Scenario: Requested large preset not qualified
- **WHEN** 1M or 10M records are requested but actual source, storage, parser, writer, index or verification constraints do not permit full equivalent work
- **THEN** clearly state actual admitted records and unavailable work; SHALL NOT extrapolate a result or silently raise the safety policy.
