## ADDED Requirements
### Requirement: Evidence-gated representative query benchmark
The shared core and application SHALL expose representative player, year, material, position, combined and opening-explorer query workloads using admitted native query APIs where supported.

#### Scenario: Native query result matches independent streamed oracle
- **WHEN** a supported format completes the selected active-game query
- **THEN** verify exact ordered full source-local result membership, independent count and requested first-page identities, and exact explorer continuation evidence where applicable
- **AND** report fresh handle or preparation cost separately from warm count/statistics and first-page calls, with explicit cache/index scope and raw trial times.

#### Scenario: Unverified or unsupported result
- **WHEN** a query exceeds the configured full-membership verification budget, rejects a capability, returns mismatched membership/count/continuation, or is cancelled
- **THEN** do not rank it or publish a verified timing, disclose the reason, and preserve all original source files.

#### Scenario: Disposable PGN query index
- **WHEN** a bounded PGN input is selected for native queries
- **THEN** use an owned disposable disk index with declared configuration and preparation cost, no sidecar modification to the source
- **AND** clean temporary resources and disclose unsupported larger input.
