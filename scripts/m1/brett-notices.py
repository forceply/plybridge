"""Record/copy exact license texts of the standalone MIT driver dependencies."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2]).resolve()
out.mkdir(parents=True, exist_ok=True)
meta = json.loads(subprocess.check_output(
    ["cargo", "+1.100.1", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(root / "Cargo.toml")],
    encoding="utf-8", errors="strict",
))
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
        candidates.update([root / "THIRD_PARTY_NOTICES.md", root / "PROVENANCE.txt"])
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
