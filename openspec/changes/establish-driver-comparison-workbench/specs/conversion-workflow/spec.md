## ADDED Requirements

### Requirement: Native SCID read capability
The product SHALL make qualified SCID game-family sources available to the shared conversion, inspection, and verification core without mandatory intermediate PGN conversion.

#### Scenario: Native source opened
- **WHEN** a valid supported SCID index is selected
- **THEN** detect its actual generation, inspect a bounded preview, count excluded native slots, and expose only supported destinations.

#### Scenario: Unsupported or incomplete source
- **WHEN** source state or fields cannot be represented completely
- **THEN** reject strict conversion or require explicit consent to the enumerated projection and report exact known losses before allowing verified output.

### Requirement: Built-in driver comparison
The application SHALL expose reproducible operation-specific driver comparisons through shared core and CLI/desktop entry points.

#### Scenario: Equivalent admitted work
- **WHEN** compatible drivers complete the same selected logical operation
- **THEN** record elapsed seconds, games, throughput, source coverage, logical digest, and applicable output size after equal-work verification with disclosed warmup/order.

#### Scenario: Wrong or unavailable driver
- **WHEN** a driver is unavailable, rejects an input, or provides incomplete or unequal output
- **THEN** disclose the reason and do not rank it as a valid speed result.

#### Scenario: Optional external reference
- **WHEN** an operator explicitly selects a trusted compatible Scid, PGN-extract, or CBTool exporter
- **THEN** run only on a bounded disposable source-family copy, preserve originals and verify exported output; no automatic installation or network use; bounded owned artifacts, reap direct child processes on every failure or cancellation.

#### Scenario: Known native projection
- **WHEN** a PGN output necessarily excludes known native-only attributes or nonplayable slots
- **THEN** disclose the exact approved projection loss and coverage, compare only equivalent representable outputs, and label admitted results as scoped rather than complete-native equivalence. Unexpected losses remain invalid.

#### Scenario: Memory measurement absent
- **WHEN** only parent process high-water memory is measured
- **THEN** label measurement limitations and do not imply per-driver memory parity.

### Requirement: Writer admission
The app SHALL expose only qualified writable formats and maintain explicit extension points for additional native and external drivers.

#### Scenario: Experimental writer candidate
- **WHEN** a candidate writer has incomplete features or insufficient independent output verification
- **THEN** leave it unavailable or distinctly experimental until separately qualified and approved, and never overwrite the source.
