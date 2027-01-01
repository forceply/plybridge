# Reviewable app dependency notice evidence

The preview inventory reads exact registry archive bytes whose SHA-256 matches
`Cargo.lock`. For missing legal text, only reviewed source-specific evidence
is admitted. `overrides.json` pins the exact package registry checksum,
upstream VCS commit, original legal-text URL, and SHA-256. This evidence is
not a replacement for preserving actual package notices.

Two dual-licensed packages, mac 0.1.1 and pathfinder_geometry 0.5.1, use the
publisher's explicitly declared Apache-2.0 option. The canonical Apache
text is from the Apache Software Foundation and is identified as standard
license text, not as the package's upstream file. The archive's actual
grant and attribution are retained. The pinned mac GitHub release commit
66afc663b68a65633ea165c742b5a9c6734581c2 had all 12 packaged files
byte-equivalent and no primary LICENSE. The Pathfinder exact upstream Git
revision could not be retrieved; its verified archive itself contains the
explicit dual grant and nine copyright-bearing source headers, preserved as
bounded verbatim comment excerpts.

SeaHash 4.1.0 lacks a complete LICENSE in both its registry archive and
the exact upstream GitLab tree 94b632aeac099031c373599313d5b5f0acbbaec0.
The official Debian rust-seahash 4.1.0-1 source copyright record identifies
upstream copyright (2019–2021 ticki and Tom Almeida), MIT terms and separate
Debian packaging copyright. Debian's published original source archive is
byte-identical to the locked registry archive, SHA-256
`1c107b6f4780854c8b126e228ea8869f4d7b71260f962fefb57b996b8959ba6b`,
31,976 bytes; an independent tar member comparison matched all 16 files.
The official Debian source description (DSC) lists the same checksum;
the fetched DSC checksum is verified, but its PGP signature was not
independently verified. The complete published copyright record is preserved,
explicitly attributed to Debian's downstream source documentation, not
misrepresented as an upstream license file.

The audit is target-specific, complete only on successful creation of
`packages.json` and `source-manifest.json`. Missing evidence, archive
checksum mismatch, and ambiguous identities fail closed. It does not claim
legal advice or system-library/standalone helper license coverage.
