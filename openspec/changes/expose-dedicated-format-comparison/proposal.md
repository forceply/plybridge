## Why
A multi-format comparison is an independent user workflow, not an optional driver under Convert. Users need an accessible, concise path to measure the same authored PGN against each selected format with transparent verification, storage and query capabilities.

## What Changes
- Add prominent Convert and Compare formats modes; preserve each mode's source, settings, and result.
- Compare starts from one strict authored PGN, always includes the PGN baseline, and explicitly selects one or more other formats. Native PlyByte and SCID4 are selected initially; optional Brett CBH/2CBH is disclosed.
- Select up to 100K, 1M or 10M records, actual smaller counts, run count, a bounded scratch budget, and an explicit folder for larger runs.
- Run core comparisons on the existing cancellable mailbox worker, display status and verification-relevant results, no source mutation or persistent scratch output.
- Show per-format storage, preparation, read, query preparation and all applicable query statuses/timings. Only exact verified comparable full-read lanes can show a relative timing; independent query timings are not ranked.
- Exercise actual keyboard/dialog/200% interactions and same-corpus native result on disposable small fixtures.

## Impact
Desktop and qualification only. No new driver, altered core comparison contract, release or publication. Large real-corpus claims require separately measured receipts.
