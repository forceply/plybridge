## ADDED Requirements

### Requirement: Optional external ChessBase PGN conversion
PlyBridge SHALL allow an operator to explicitly select an independently installed trusted CBTool executable for CBH or 2CBH to PGN only, without altering the default native driver.

#### Scenario: Verified output
- **WHEN** an operator selects the optional trusted executable and explicitly consents to native portable projection
- **THEN** the app SHALL use a disposable bounded source family and validate complete staged output against the admitted native logical source before no-replace publication
- **AND** the receipt SHALL declare executable digest, configuration, projection coverage and verification

#### Scenario: Invalid or interrupted external output
- **WHEN** output differs, is missing, invalid, cancelled or exceeds execution or output bounds
- **THEN** the app SHALL fail or cancel without publishing output, modifying original source, replacing any existing path or silently substituting the native driver

#### Scenario: Unsupported conversion
- **WHEN** the selected format pair, executable or consent does not meet admission
- **THEN** the app SHALL refuse the external route before execution
