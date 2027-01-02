## ADDED Requirements

### Requirement: Adaptive source-first workspace
The desktop SHALL present a focused source selection state before inspection and show a concise, adaptive route workspace after inspection with a named source action, available output formats, readable file identity/location, fidelity policy, operation controls and real preview content.

#### Scenario: No source selected
- **WHEN** no source has been inspected
- **THEN** the primary source chooser and supported format families are available without inactive destination/conversion controls or an empty preview table
- **AND** an inspection failure or ongoing inspection retains meaningful recovery or cancellation status

#### Scenario: Source inspected and text enlarged
- **WHEN** a source is inspected and the window is narrowed or text is enlarged up to 200%
- **THEN** cards and controls adapt to the available width and remain reachable by keyboard, with selected format explicitly identified and preview limited to observed records

### Requirement: Progressive disclosure without hiding outcomes
The desktop SHALL expose current status, validation, benchmark lane admission, publication outcome, source/runtime warnings, errors and loss/coverage summary in the active workspace independent of optional technical detail disclosure.

#### Scenario: Technical details collapsed
- **WHEN** the technical panel is collapsed
- **THEN** material warnings, errors and result qualification remain visible and technical driver/version, static plan notes, full path and loss examples remain available from a named expandable control
- **AND** changing a route cannot present a prior route's verification as the current result

#### Scenario: Real interaction qualification
- **WHEN** the workspace is qualified
- **THEN** real desktop interaction tests demonstrate source selection, actual conversion and receipt verification, cancellation, technical disclosure, keyboard reachability at 200% and narrow widths, with screenshots for visual assessment


#### Scenario: Long preview metadata and cancelled output
- **WHEN** the user selects a preview row using the native table keyboard or pointer navigation
- **THEN** complete player names and event text are available inline without shifting keyboard focus or opening a dialog, in a height-bounded scrollable detail area that keeps the selected table reachable at narrow widths and 200% text
- **AND** a cancelled partial conversion does not imply verified zero losses; observed nonzero losses, cleanup warnings and residue remain visible
- **AND** resting dark-theme input controls retain discernible borders without changing the native focus presentation


#### Scenario: Semantic result badge contrast
- **WHEN** a verified, limited-scope, warning or invalid result badge is presented in light or dark mode
- **THEN** its state remains textual and accessible, with foreground/background contrast at least 4.5:1 and a visible border; the application explicitly supplies the label foreground rather than relying on toolkit inheritance
- **AND** actual rendered filled-success pixels are qualified at 100% and 200% in both themes, alongside palette tests for all admitted semantic states and outline surfaces
