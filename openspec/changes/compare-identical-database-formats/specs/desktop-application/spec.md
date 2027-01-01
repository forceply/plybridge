## ADDED Requirements

### Requirement: Dedicated same-corpus format comparison
The desktop SHALL expose an accessible, first-class comparison mode equally prominent alongside Convert, using the shared verified format-suite core without altering the conversion route.

#### Scenario: Independent workflow and explicit controls
- **WHEN** the user selects Compare formats
- **THEN** the workspace SHALL offer an authored PGN source, mandatory PGN baseline and alternative format choices, record cap, scratch limit and location, and repeated runs
- **AND** it SHALL prevent execution without a source and alternative, or when larger scale requires a missing explicit scratch folder
- **AND** an active run SHALL expose cancellation and progress without switching modes, while completed mode switches retain each mode's own state

#### Scenario: Honest verified results
- **WHEN** a format suite finishes
- **THEN** the result SHALL present actual selected game count, source unchanged status and per-format storage, preparation, full-read and available query timings with explicit verification scope and failures
- **AND** the summary SHALL present all selected formats together with explicit status, with optional detailed query/driver evidence and checked scratch cleanup warning
- **AND** a user-selected local JSON receipt SHALL be saved atomically without replacing an existing file
- **AND** no invalid, scoped, unavailable, unmatched or scratch-cleanup-incomplete observation SHALL be silently omitted or ranked as an exact speed win
- **AND** independently timed query observations SHALL NOT be promoted to relative performance claims

#### Scenario: Accessible review
- **WHEN** the desktop is qualified at enlarged text
- **THEN** real keyboard navigation, responsive 200% reflow and native file/folder dialogs SHALL exercise a two-format synthetic comparison and actual result controls with full focused-control viewport containment
- **AND** the observed source SHALL remain unchanged, temporary outputs removed, and the existing Convert workflow preserved
