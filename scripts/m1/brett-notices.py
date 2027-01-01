"""Record/copy exact license texts of the standalone MIT driver dependencies."""
import hashlib
import json
import re
from pathlib import Path
import shutil
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2]).resolve()
# The extracted code is mostly byte-identical upstream source.  Verify the
# reviewed local exception explicitly rather than silently dropping the
# modified writer from the ordinary verbatim-source hash list.
provenance = (root / "PROVENANCE.txt").read_text(encoding="utf-8")
verbatim = re.findall(r"^([0-9a-f]{64})  (src/[^\s]+)$", provenance, re.MULTILINE)
patched = re.findall(r"^Patched SHA256 ([0-9a-f]{64})  (src/[^\s]+)$", provenance, re.MULTILINE)
patches = re.findall(r"^Patch SHA256 ([0-9a-f]{64})  (patches/[^\s]+) ", provenance, re.MULTILINE)
if len(verbatim) != 29 or patched != [
    ("2aee35dfd71812680ee8e9e9b5191302301d1f05b0f635171e64e8ada20d8c09", "src/twocbh/writer.rs")
] or patches != [
    ("6f2aada0f4b55e6cfb3237c7e10ca8cdc392f0be182a30aac21a1b4bd864c167", "patches/0001-fresh-2cbh-empty-annotator.patch")
] or "caf5b252675e0e0cad40a5bc299d8ff02da3a30bf31af6fae85f32e6f5aa7f0f" not in provenance:
    raise RuntimeError("Unexpected exact extracted/patched Brett source manifest")
entries = verbatim + patched + patches
if len({name for _, name in entries}) != len(entries):
    raise RuntimeError("Duplicate extracted Brett source identity")
for digest, name in entries:
    path = root / name
    if path.is_symlink() or not path.resolve().is_relative_to(root) or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise RuntimeError(f"Extracted Brett source or local patch mismatch: {name}")
out.mkdir(parents=True, exist_ok=True)
meta = json.loads(subprocess.check_output(
    ["cargo", "+1.100.1", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(root / "Cargo.toml")],
).decode("utf-8", errors="strict"))
report = []
for package in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    src = Path(package["manifest_path"]).parent
    ident = package["name"] + "-" + package["version"]
    dest = out / ident
    dest.mkdir(exist_ok=True)
    candidates = {
        p for p in src.iterdir()
        if p.is_file() and p.name.lower().startswith(("license", "licence", "copying", "notice", "unlicense"))
    }
    lic_file = package.get("license_file")
    if lic_file:
        file = (src / lic_file).resolve()
        if not file.is_file() or not file.is_relative_to(src.resolve()):
            raise RuntimeError(f"{ident}: missing/escaping license_file")
        candidates.add(file)
    if src == root:
        candidates.update([root / "THIRD_PARTY_NOTICES.md", root / "PROVENANCE.txt", root / patches[0][1]])
    fallback = None
    if not candidates and (package["name"], package["version"]) in {
        ("cozy-chess", "0.3.4"), ("cozy-chess-types", "0.2.2")
    }:
        # Both published crates omit the workspace-root MIT license. Their
        # exact registry VCS receipt points at this same upstream commit.
        vcs = json.loads((src / ".cargo_vcs_info.json").read_text(encoding="utf-8"))
        commit = "1d8a04d1510071931132ce11e988ced0d41807c8"
        file = root / "dependency-notices" / "cozy-chess-MIT.txt"
        digest = "c842e98d11e9c162fd785d273ecf0fdde064d3d01472861ac59ffe0242e02c56"
        if (package["license"] != "MIT" or vcs["git"]["sha1"] != commit
                or hashlib.sha256(file.read_bytes()).hexdigest() != digest):
            raise RuntimeError(f"{ident}: exact upstream notice identity changed")
        candidates.add(file)
        fallback = f"https://github.com/analog-hors/cozy-chess/blob/{commit}/LICENSE"
    if not candidates:
        raise RuntimeError(f"{ident}: no package license text")
    files = []
    for file in sorted(candidates):
        if file.is_symlink():
            raise RuntimeError(f"{ident}: license symlink not distributed")
        target = dest / file.name
        if target.exists():
            raise RuntimeError(f"{ident}: duplicate license basename")
        shutil.copyfile(file, target)
        files.append({"name": target.name, "sha256": hashlib.sha256(target.read_bytes()).hexdigest()})
    report.append({"name": package["name"], "version": package["version"],
                   "license": package.get("license"), "source": package.get("source"),
                   "license_provenance": fallback, "files": files})
(out / "packages.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8", newline="\n")
print(f"Preserved complete package license files for {len(report)} exact standalone driver packages.")
