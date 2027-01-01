# Compare identical database formats

## Why

PlyBridge's existing single-source reader and query benchmarks answer which driver handles an existing database. They do not answer the practical question: what happens when one chess corpus is stored in several formats? Provide an equally prominent comparison workbench alongside Convert so users can see verified storage, preparation, read and query results on their own hardware, including PlyByte when it is genuinely advantageous.

## What changes

- A shared, offline, one-run benchmark suite admits one ordered authored PGN sample, creates private, fresh verified format families and reports the actual admitted count and fidelity.
- PGN, native PlyByte and native SI4 are the first core storage lanes. Optional classic CBH and generation 0x26 2CBH use the separate MIT Brett writer only within its actual strict portable contract. Unsupported or unverified lanes remain visible, not ranked.
- Present file-family storage, conversion/index preparation, full read, and representative player/year/material/position/combined/explorer workloads as distinct tasks, with exact content/query parity and raw measurements.
- Dedicated Compare formats mode, equivalent CLI and JSON report, explicit scale/format/scratch budget, progress and cancellation. Presets 100K/1M/10M are requested sample ceilings, not claims of completed qualification at those scales.
- Retain all existing single-source benchmarks, ordinary conversion and license boundaries.

## Non-goals

Do not grant complete native-source equivalence, arbitrary ChessBase writing, SI5 writing, unbounded PGN indexing or comparative search performance against unavailable external query APIs. Do not drop caches/disable durability, force a 10M job, claim universal fastest, send data, or release a product solely on synthetic tests. The scale campaign is separate from implementing a correct bounded workflow.
