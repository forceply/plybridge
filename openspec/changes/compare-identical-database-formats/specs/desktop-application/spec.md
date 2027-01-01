## ADDED Requirements

### Requirement: Prominent accessible format comparison mode
The desktop application SHALL present Compare formats as a first-class peer of Convert, using the same accessible visual system, with a concise source, scale, format and scratch selection path and dominant benchmark action.

#### Scenario: Run a format comparison
- **WHEN** the user chooses a supported source and valid bounded configuration in Compare formats
- **THEN** show clear enabled action, cancellable asynchronous progress, actual selected corpus count and per-format results grouped by storage, build/preparation, full read and query work
- **AND** label unavailable or invalid entries rather than omit them, with precise reason in an accessible detail disclosure; highlight a measured advantage only when equal-work verification admits it.

#### Scenario: Large text and assistive navigation
- **WHEN** the user navigates the benchmark mode with keyboard or enlarged text
- **THEN** all controls and reported verification states SHALL have meaningful accessible names and stable focus, actual focused bounds SHALL be visible without horizontal clipping at the supported responsive widths, and switching modes SHALL preserve clear context without disrupting an active job.
