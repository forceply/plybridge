## ADDED Requirements

### Requirement: Isolated MIT Brett export comparison
PlyBridge SHALL expose an optional separately built Brett format helper for a supported source format without changing native default behavior.

#### Scenario: Valid independent projected result
- **WHEN** the selected helper produces the same complete admitted logical output for an equal export task
- **THEN** the app SHALL expose verified scope, exact count/digest, executable identity and measured timings

#### Scenario: Known unsupported or invalid reference output
- **WHEN** the source has unsupported generation/annotation scope or helper cannot produce equal output
- **THEN** the app SHALL report unavailable or invalid respectively, without awarding a speed rank

#### Scenario: Provenance and original preservation
- **WHEN** the helper is built or invoked
- **THEN** full MIT ancestry notices SHALL remain available, and execution SHALL use bounded disposable source paths rather than original source family paths
