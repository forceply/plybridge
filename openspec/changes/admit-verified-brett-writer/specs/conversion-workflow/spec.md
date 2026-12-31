## ADDED Requirements

### Requirement: Explicit isolated Brett writer admission
The application SHALL admit an operator-selected trusted external Brett helper only for strict portable authored PGN to a fresh classic CBH, generation 0x26 2CBH, or SI4 output folder.

#### Scenario: Strict portable writer
- **WHEN** the operator selects the explicitly admitted writer and new folder
- **THEN** copy bounded input into disposable staging, run the child with fixed write arguments without original input path, and independently reopen the exact complete regular family before publication.

#### Scenario: Authored content and target metadata
- **WHEN** the output has changed authored facts, omitted or unresolved annotations, unsupported coverage, unexpected family members, or nonplayable/deleted records
- **THEN** reject publication; only explicitly admitted generated target metadata normalization may be separately accounted with exact authored digest equality and no permitted original source losses.

#### Scenario: Cancellation, resource limit and destination race
- **WHEN** cancellation, timeout, monitored output limits or a competing destination path appear
- **THEN** terminate and reap the child, preserve existing paths, and remove or explicitly report only owned staging without implicit native fallback.

#### Scenario: Standalone verification
- **WHEN** an operator selects a previously published family with explicit output format
- **THEN** independently reopen the exact regular family and compare exact portable source and destination logical content, including target normalization counts.
