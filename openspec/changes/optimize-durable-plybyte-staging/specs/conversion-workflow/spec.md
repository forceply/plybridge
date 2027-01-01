## ADDED Requirements

### Requirement: Bounded durable native conversion batches
The system SHALL accumulate admitted records only inside private owned staging, up to a bounded record count and estimated serialized payload per native durable transaction. A single larger already admitted record SHALL be isolated rather than silently dropped, and native parser/map/transaction bounds SHALL remain effective.

#### Scenario: Representative bulk native output
- **WHEN** a supported source is converted to a fresh PlyByte output
- **THEN** native durable transactions are amortized in bounded batches, and complete staged logical readback must match source count and digest before non-replacing atomic publication

#### Scenario: Cancellation or input failure after a committed batch
- **WHEN** cancellation or malformed input occurs before publication
- **THEN** the reported durable prefix equals committed records, any uncommitted batch is discarded, no destination is published, and cleanup residue is explicitly reported if removal fails
