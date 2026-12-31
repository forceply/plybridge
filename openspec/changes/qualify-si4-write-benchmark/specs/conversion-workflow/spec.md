## ADDED Requirements

### Requirement: Strict verified SI4 writer comparison
The application SHALL provide an optional native ScidVault versus independently installed official Scid writer benchmark on the same strictly admitted portable PGN data.

#### Scenario: Equivalent output
- **WHEN** both writers produce fresh SI4 families with matching complete logical content, source coverage and ordered game count
- **THEN** each lane reports verified end-to-end elapsed trials, median, throughput, exact output bytes, source and executable identity and qualification scope.

#### Scenario: Unequal output or writer error
- **WHEN** a writer reports warnings, produces incomplete output, fails, omits content or differs in any admitted logical fact
- **THEN** that lane is invalid and no speed ranking is admitted for its trials.

#### Scenario: Bounded independent execution
- **WHEN** a benchmark is started
- **THEN** use bounded disposable copies and fresh family directories, disclose staging/time bounds, observe cancellation, reap the owned child and remove only owned output, without modifying or replacing a user path.

#### Scenario: Reference not present
- **WHEN** the user has no trusted installed official Scid Tcl executable
- **THEN** do not download, bundle or substitute GPL reference code or claim qualified official performance.
