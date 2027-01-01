## ADDED Requirements

### Requirement: Coherent professional native utility workspace

The desktop SHALL provide a consistent, responsive native-style shell for both conversion and same-corpus comparison, using semantic toolkit controls, clear visual hierarchy, large focusable targets and minimally necessary visible text without hiding critical facts.

#### Scenario: Source not yet selected
- **WHEN** the user opens the desktop or switches to a workflow with no source
- **THEN** a persistent contextual mode toolbar and a compact actionable source state SHALL use the workspace deliberately, without an oversized isolated CTA, empty inactive destination form, fake data or duplicate brand heading
- **AND** source selection SHALL be the clear primary action; no other required control is hidden or presented as functional before admission.

#### Scenario: Source admitted and destination configured
- **WHEN** the source preview is available
- **THEN** the main workspace SHALL show meaningful source identity, actual bounded data and relevant warnings, while an adaptive inspector groups destination, fidelity, driver and current primary actions
- **AND** actual format selection, output readiness, loss consent and source integrity SHALL be visible and keyboard operable
- **AND** route changes SHALL clear stale current outcomes without destroying the other mode's state.

#### Scenario: Job running and terminal outcome
- **WHEN** a conversion or comparison is active or has completed
- **THEN** the workspace SHALL show current phase, actual available progress, and reachable cancellation or truthful terminal outcome
- **AND** results SHALL explicitly distinguish verified, invalid, unavailable, failed or cancelled behavior; source/output/cleanup integrity and required loss/coverage are never hidden by optional technical disclosure
- **AND** receipts and recovery actions SHALL be reachable without navigating an unrelated view.

#### Scenario: Comparison mode
- **WHEN** a user configures or views format comparison
- **THEN** the same shell SHALL present mandatory baseline, selected formats, scratch/scale/trials and one current primary action, with explicit larger-input requirements
- **AND** the result SHALL present admitted and rejected formats together with actual scope and status, compact comparison rows, and detailed evidence on demand
- **AND** no unverified or non-equivalent result SHALL be ranked or described as a universal winner.

#### Scenario: Export current benchmark evidence
- **WHEN** a native read, query, independent export or fresh-write benchmark returns a report
- **THEN** the current result SHALL expose an explicitly named receipt action that saves the exact versioned benchmark report, including invalid/unavailable/scoped lanes and evidence, to a new local file without overwrite
- **AND** prior conversion receipts and diagnostics SHALL remain accessible and distinctly labelled; prior success text SHALL NOT precede or masquerade as the current benchmark outcome
- **AND** saving, cancellation or failure SHALL NOT replace the current operation's identity with a prior result, and receipt feedback SHALL have a separate accessible status.

### Requirement: Adaptive accessible workspace and verified quality

The desktop SHALL maintain responsive interaction and native accessibility across supported display sizes, text scales, and themes, with actual visual and accessibility qualification distinct from core correctness.

#### Scenario: Narrow, enlarged and appearance changes
- **WHEN** text is enlarged to 200%, the window narrows, or the theme changes
- **THEN** controls SHALL reflow in logical order, preserve focus and semantic role, provide readable contrast and full labels, and avoid clipping required actions
- **AND** an adjustable pane SHALL not require inaccessible pointer-only dragging for an essential workflow.

#### Scenario: Native actual accessibility and visual qualification
- **WHEN** a redesign candidate is considered for release
- **THEN** actual native application screenshots SHALL cover initial, inspected, destination-ready, running/cancelled, completed/failed and comparison entry/config/results/details across ordinary/narrow size and light/dark/200%
- **AND** critical human-readable visual review and actual keyboard/focus/AT evidence SHALL be recorded for all states, preserving shared core result verification and file safety
- **AND** native Mac content accessibility, not only titlebar or Linux virtual tree, SHALL be proven with actual controlled native client evidence; missing inner AX nodes or unverified native screen-reader operation shall remain an explicit release blocker, never represented as passed
- **AND** user visual acceptance SHALL be separate from successful automated checks.
