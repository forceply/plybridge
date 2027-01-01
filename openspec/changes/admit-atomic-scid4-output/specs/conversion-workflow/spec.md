## ADDED Requirements

### Requirement: Fresh native SI4 destination
The application SHALL support only separately qualified fresh SI4 family destinations, distinguished from an existing input index.

#### Scenario: New destination
- **WHEN** an admitted source is exported to SI4
- **THEN** create a new complete database folder containing three native siblings, with no existing path replaced.

#### Scenario: Strict source and explicit scope
- **WHEN** the input contains nonportable native attributes or source-local IDs
- **THEN** refuse strict export or require explicit counted portable projection approval, and still reject every unsupported remaining source fact.

#### Scenario: Whole-family verification
- **WHEN** staged writer output is ready
- **THEN** reopen the complete family and compare exact admitted portable content and record order, distinguishing destination-generated native metadata from source facts.

### Requirement: Bounded and safe family finalization
The native SI4 route SHALL preserve source data and publish only a fully verified directory using no-replace atomic same-volume publication.

#### Scenario: Source reader or writer stops
- **WHEN** the producer fails, the writer rejects a record, a bounded channel disconnects, or cancellation occurs
- **THEN** terminate and join the owned workers, leave the source unchanged, and remove or explicitly report only owned staging.

#### Scenario: Final destination race
- **WHEN** a competing path including a directory or link appears before finalization
- **THEN** refuse publication without replacing or removing that path; no partial destination family shall be installed.

#### Scenario: Unsupported platform or filesystem
- **WHEN** a no-replace atomic family operation is unavailable
- **THEN** report the error and never substitute a non-atomic or replacing publication method.

#### Scenario: Standalone consumer
- **WHEN** a complete SI4 family has been published
- **THEN** support standalone logical verification and qualify independent official Scid readback of the actual final family before claiming support.
