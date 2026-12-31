# First conversion and benchmark workbench (candidate)
The first preview retains the existing GPL-3.0-or-later GPUI/CLI design and brings published MIT native libraries into a coherent pinned graph: ChessDB 0.5.0, GigaChess 0.6.1, PlyByte 0.4.0, PgnVault 0.4.1, CBVault 0.10.0, ScidVault 0.3.1. The application depends on their public registry releases, not a proprietary conversion service.

| Format | Native read | New output |
|---|---|---|
| PGN | Yes | PGN, PlyByte |
| PlyByte (.pbyte) | Yes | PGN, PlyByte |
| CBH, 2CBH | Playable records, declared incomplete source metadata and explicit consent | PGN, PlyByte |
| CBV/CBZ | Unencrypted single family: max 4096 members, 64 MiB packed/decoded each and 512 MiB aggregate decoded; explicit consent | PGN, PlyByte |
| SCID SI3/SI4/SI5 | Driver API read, legacy text UTF-8 contract; platform/fixture qualification separately evidenced | PGN, PlyByte |
| SCID writing | Upstream fresh SI4 writer exists; app destination not yet admitted | Unavailable |
| CBH/2CBH writing | No reliable app writer yet | Unavailable |

Use `plybridge drivers`, `plybridge inspect SOURCE`, or `plybridge --json benchmark --runs 3 SOURCE`. Native projection is opt-in using `--allow-native-projection`; all admitted output is independently reopened and compared before no-replace publication. PGN projection includes exact count of unsupported native metadata groups/IDs. Unknown/corrupt playable records fail closed, and excluded nonplayable/deleted slots or representational coverage gaps are exposed. The current PlyByte 0.4 native API requires .pbyte extension, including for renamed content.

The built-in independent SCID reference lane uses `plybridge --json benchmark --runs 3 --scid-reference /path/to/scidpgn SOURCE.si4` (or the desktop "Compare SCID export…" action). Only choose a trusted installed executable. It runs against an owned, bounded disposable copy; timed PGN output generation includes subprocess startup, 1 ms cancellation polling interval (scheduler jitter possible), and flush/sync. Preflight, warmup, and verification are separate and identical in scope for both lanes. These are real export comparisons, not raw-read versus export. Each trial must match the exact projected logical digest/count. The built-in PgnVault direct/wrapper lane is an internal implementation comparison, not a competitor. Nonqualified external lanes remain visible as unavailable. No claim of full native fidelity or isolated memory speedup is made.

The independent reference was sourced from Debian's actual Scid 4.7.4+dfsg1-2.1 package (GPL-2.0; separate external executable only), package SHA256 9d1fff722045696dbc7d69bcbd615a2eb7d9d2a024acbfa2175d15ea7d5f1f4b. The reference is not included in this repository or distributed with the application. The optional external benchmark is a general trusted-program boundary, not a sandbox for untrusted executables.
- [Official Scid import docs](https://sourceforge.net/p/scid/wiki/HowToImportGames/)
- [oschess-cb-bridge](https://github.com/asavis/oschess-cb-bridge): current public read tool; no verified writer exposed.
- [Brett](https://github.com/apsuaserkan/Brett-chess): MIT reader/writer candidate, incomplete 2CBA annotation representation; separately qualify before inclusion.
- SI4 native writer from ScidVault provides staged fresh-directory output. App admission must include atomic family staging/cleanup, exact loss coverage and independent official Scid reopen. Do not promise arbitrary in-place writing.

Digest v2 preserves source evidence but normalizes the explicit handle-local SCID snapshot namespace; that per-open nonce is not a persistent file identity. The origin's presence/generation, source record ID, schema and raw bytes remain covered. Stored native provenance remains unchanged.

## Additional external export references
- PGN: `plybridge --json benchmark --pgn-reference /path/to/pgn-extract SOURCE.pgn`. Latest tested upstream GPL-3 version 26-09, revision fa7a9c7c9384801aa8190c9d1e20ee4c516a1a7c. The strict PGN logical comparison preserves literal comment text; a tool that changes annotation text or splits a game does not pass, even when its own exit status is successful. Actual black-box synthetic cases: comments immediately after a move number split an input game into two; documented `--keepbroken` did not repair this; ordinary comment formatter adds spaces inside brace text. No unsupported output is ranked, no input rewritten for the competitor.
- CBH/2CBH: `plybridge --json benchmark --cbtool-reference /path/to/cbtool SOURCE.cbh`. Current upstream AGPL 3 source 0700d7708ed605464c8eff271aba1dd0b6b5851a; external command `pgn SOURCE --lang en --out TARGET`, with upstream default worker settings unless the operator configured CBTOOL_THREADS. Verify all projected facts; language and native annotation coverage can differ, so no full-native-equivalence claim.
- Each report includes selected executable SHA-256, adjacent Scid interpreter SHA when found, backend settings, input/output bytes, exact source coverage, and explicit known permitted projection losses. **Verified projection** means equal representable PGN output, not complete native source fidelity. A mismatched or unexpected omission is invalid, receives no median/rate. Direct child processes are killed and reaped on cancellation and error; stderr is discarded to avoid unbounded diagnostic files. Native writes enforce an exact 2-GiB output limit; trusted external output length is polled at 1 ms and rejected above that threshold (best-effort stop, not a security sandbox). All reference executables are user-installed, hand-selected, separate programs; none is linked, bundled or downloaded by the app.
