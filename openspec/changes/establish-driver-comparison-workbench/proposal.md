## Why
PlyBridge must be a useful local conversion and comparison workbench rather than a wrapper around one format. Released ForcePly native drivers can now be used without prerelease dependencies. Correctness and transparent format coverage precede claims about speed.

## What Changes
- Promote SCID v3/v4/v5 source reads and integrated read/export benchmarks into the active first preview alongside the ChessBase read change.
- Expose native driver selection/capabilities and optional, user-selected official Scid PGN exporter, with explicit verification and unavailable lanes.
- Pin the published compatible native ecosystem; keep PGN and PlyByte destinations, with explicit native-source projections.
- Preserve the future separate multi-file SI4 destination and experimental third-party writer qualification stages.

## Impact
- Affected specs: conversion-workflow
- Affected code: shared Rust core, CLI, GPUI desktop, fixture and qualification harness.
- Existing platform, accessibility and packaging acceptance requirements remain in force. This change does not authorize publication.
