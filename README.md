<h1 align="center">PlyBridge</h1>

<p align="center">
  <strong>Your chess data. Any format.</strong><br />
  Local-first desktop application and CLI for database conversion, inspection, verification and reproducible comparison. Developer preview; not a stable release.
</p>

<p align="center">
  <a href="https://github.com/forceply/plybridge/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-GPL-3.0--or--later-blue?style=flat-square" alt="GPL-3.0-or-later license"></a>
  <img src="https://img.shields.io/badge/status-developer%20preview-orange?style=flat-square" alt="Developer preview">
</p>

<p align="center">
  <a href="https://forceply.com/libraries">ForcePly libraries</a> · <a href="https://github.com/forceply/plybridge">Source repository</a>
</p>

---

Status: M1 developer-preview foundation accepted at qualified production checkpoint 5e71a0b; The current candidate adds native ChessBase and SCID reading, fresh SI4 directory output, optional independently verified Brett CBH/2CBH/SI4 writing and integrated read/query/write comparisons. Real format conversion, inspection and logical verification are implemented in the shared native core and CLI; the GPUI desktop uses that core. Final platform qualification and release acceptance remain pending. See the [M1 product guide and qualification](docs/m1-product.md) for current evidence and limitations. Not a stable release.

## Compare your database formats

Choose **Compare formats** alongside **Convert** to evaluate the same authored PGN sample stored as PGN, PlyByte, SCID4 or admitted ChessBase families. One local run separately reports storage, verified construction, complete logical reads and native queries. Only genuinely equivalent, verified full-read work receives a comparative speed highlight; unsupported or mismatched lanes remain visible. No cloud upload, no data replacement, and no universal fastest claim. Requested 100K/1M/10M presets report the actual admitted corpus and resource limitations.

CLI example (the existing scratch directory must have the selected budget plus free-space reserve):

```sh
plybridge --json benchmark-formats games.pgn \
  --formats pgn,plybyte,si4 --records 100000 --runs 3 \
  --scratch-dir /path/to/local/scratch --scratch-mib 2048 \
  --receipt comparison.json
```

The same-corpus suite is a development candidate; see its [methodology and limitations](docs/benchmarks.md#same-corpus-format-suite) and [OpenSpec change](openspec/changes/compare-identical-database-formats/proposal.md).

- [First preview capability and integrated comparison workbench](docs/first-preview.md)
- [Architecture](docs/architecture.md)
- [Product development roadmap](docs/roadmap.md)
- [GUI toolkit decision](docs/gui-decision.md)
- [Benchmark integrity](docs/benchmarks.md)
- [GUI and accessibility lab](docs/gui-lab.md)
- [Driver roadmap](docs/drivers.md)
- [Contributing](CONTRIBUTING.md)
- [Active OpenSpec change](openspec/changes/add-chessbase-read-conversion/proposal.md)

Developed by ForcePly, also the creators of PlyByte and CBVault. GPL-3.0-or-later application code; dependency compatibility must be audited before distribution.

## ForcePly ecosystem

PlyBridge is a developer-preview application, not a published database library.

- [ChessDB](https://github.com/forceply/chessdb) — Shared contracts for native chess-database interchange.
- [GigaChess Rust](https://github.com/forceply/gigachess-rs) — Rules and compact chess position representation.
- [CBVault](https://github.com/itshak/cbvault) — Read ChessBase databases, opening books and archives directly.
- [ScidVault](https://github.com/forceply/scidvault) — Read SCID v3/v4/v5 and export fresh SI4 databases.
- [PgnVault](https://github.com/forceply/pgnvault) — Parse, validate, stream and edit PGN; optional native ChessDB driver.
- [PlyByte (experimental)](https://github.com/forceply/plybyte) — Transactional native storage engine under development.

These links describe related libraries, not a promise that every driver is integrated in the current preview.

[Explore ForcePly](https://forceply.com/libraries) · [Architecture and compatibility](https://forceply.com/developers#compatibility)
