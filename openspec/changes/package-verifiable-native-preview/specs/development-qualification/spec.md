## ADDED Requirements

### Requirement: Exact source and complete notice native preview packaging
The system SHALL package only an explicitly identified reviewed source candidate into platform-native review artifacts, with exact executable architecture, application GPL source and notice identity, actual target-specific normal/build dependency provenance and complete admitted notices, and a separately identified standalone MIT helper. Missing source or required notice evidence SHALL block the package instead of inventing or silently omitting it.

#### Scenario: Native preview archive qualification
- **WHEN** an exact-candidate preview packaging run completes its native release builds and license inventory
- **THEN** the output archive is independently extracted to a fresh directory, every member and SHA-256 is verified, native architecture/signature constraints are checked, and real extracted CLI/helper workflows (and real Linux desktop interactions) must pass before review artifact upload

#### Scenario: Missing notice, altered archive or failed entry point
- **WHEN** any required legal/source receipt, exact archive member hash, executable architecture, native signature or actual extracted entry-point qualification fails
- **THEN** no corresponding binary preview archive is uploaded; qualification records the failure without a public release or automatic waiver
