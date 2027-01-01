# Package verifiable native review previews

Provide usable native review builds of the exact source candidate without publishing a release. Existing native/desktop qualification remains active; package construction adds release executables, complete target-specific license and source identity evidence, and actual archive extraction/entry-point verification.

## Scope
- macOS ad hoc-signed .app, Windows portable ZIP (graphical desktop + separate CLI), Linux archive, each with separate adjacent MIT Brett helper.
- Exact project source archive, GPL license, target application dependency and standalone helper notice/source manifests, hashes and concise usage instructions.
- Manual, exact-commit, read-only GitHub workflow; no automatic release, tag, installer or system modifications.
- Preserve source license evidence, strict correctness, actual Linux packaged desktop interaction; report native Mac/Windows AT and device acceptance separately.
