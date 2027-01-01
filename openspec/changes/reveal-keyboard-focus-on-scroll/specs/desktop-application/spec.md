## ADDED Requirements

### Requirement: Visible keyboard focus in scrollable workspace
The desktop SHALL minimally reveal a newly focused workspace control in the outer vertical viewport, using the real target layout geometry and preserving existing focus semantics and accessibility.

#### Scenario: Newly focused control outside the viewport
- **WHEN** keyboard navigation focuses a visible or offscreen active control in the scrollable workspace
- **THEN** its full actual bounds are brought inside the viewport where geometrically possible, with focus indication readable without manual scrolling, and without moving keyboard focus to another control

#### Scenario: User scrolls away from focused control
- **WHEN** the user manually scrolls while focus stays on the same control
- **THEN** subsequent painting or progress updates SHALL NOT snap the viewport back to that control
- **AND** the next actual keyboard focus change SHALL reveal its newly focused control

#### Scenario: Explicit reflow with retained focus
- **WHEN** text size or the client viewport dimensions change while the same workspace control retains focus
- **THEN** its real layout SHALL be reassessed and the control revealed if clipped, without changing focus
- **AND** unchanged viewport and text size SHALL NOT cause repeated reveal during manual scroll

#### Scenario: Real visual focus qualification
- **WHEN** the workspace is qualified at enlarged text and narrow widths
- **THEN** real keyboard traversal checks SHALL assert focused-control component geometry within the actual client viewport, including conditional nested driver actions
- **AND** screenshots and the independent manual-scroll check SHALL be captured without test-only scrolling to reveal focus
