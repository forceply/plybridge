"""Read back and verify an exact native preview archive without installing it."""
from __future__ import annotations
import argparse
import importlib.util
import json
from pathlib import Path, PurePosixPath
import stat
import subprocess
import sys
import tarfile
import zipfile

spec = importlib.util.spec_from_file_location("package_preview", Path(__file__).with_name("package-preview.py"))
pack = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pack)


def safe_member(name: str) -> None:
    p = PurePosixPath(name)
    if p.is_absolute() or ".." in p.parts or "\\" in name or not p.parts or ":" in p.parts[0]:
        raise ValueError("Unsafe archive member path")
    if p.parts[0] not in ("PlyBridge-preview", "__MACOSX"):
        raise ValueError("Unexpected archive top-level member")


def safe_relative(name: str) -> None:
    p = PurePosixPath(name)
    if p.is_absolute() or not p.parts or ".." in p.parts or "\\" in name or ":" in p.parts[0] or "\n" in name or "\r" in name:
        raise ValueError("Unsafe relative package path")


def verify_archive(output: Path, extract: Path) -> dict:
    evidence = json.loads((output / "package-evidence.json").read_text(encoding="utf-8"))
    name = evidence["archive"]
    if Path(name).name != name or "\\" in name:
        raise ValueError("Unsafe archive name")
    archive = output / name
    if pack.digest(pack.regular(archive)) != evidence["archive_sha256"] or archive.stat().st_size != evidence["archive_bytes"]:
        raise ValueError("Archive hash/size mismatch")
    if extract.exists():
        raise FileExistsError("Extraction requires a new directory")
    extract.mkdir(parents=True)
    system, _ = pack.TARGETS[evidence["target"]]
    if name.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            seen = set()
            for m in z.infolist():
                safe_member(m.filename)
                if m.filename.casefold() in seen or stat.S_ISLNK(m.external_attr >> 16):
                    raise ValueError("Duplicate/symlink ZIP entry")
                seen.add(m.filename.casefold())
                if system != "macos" and PurePosixPath(m.filename).parts[0] != "PlyBridge-preview":
                    raise ValueError("Unexpected ZIP metadata outside package")
            if z.testzip() is not None:
                raise ValueError("ZIP CRC mismatch")
            if system != "macos":
                z.extractall(extract)
        if system == "macos":
            subprocess.run(["ditto", "-x", "-k", str(archive), str(extract)], check=True)
    elif name.endswith(".tar.gz") and system == "linux":
        with tarfile.open(archive, "r:gz") as tar:
            seen = set()
            for m in tar.getmembers():
                safe_member(m.name)
                if PurePosixPath(m.name).parts[0] != "PlyBridge-preview" or m.name.casefold() in seen or not (m.isfile() or m.isdir()):
                    raise ValueError("Unexpected archive member type or duplicate")
                seen.add(m.name.casefold())
            tar.extractall(extract, filter="data")
    else:
        raise ValueError("Unexpected native archive type")
    stage = extract / "PlyBridge-preview"
    manifest = {}
    for line in pack.regular(stage / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        sha, rel = line.split("  ", 1)
        safe_relative(rel)
        if rel in manifest or len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha):
            raise ValueError("Malformed checksum manifest")
        manifest[rel] = sha
    observed = {e["name"]: e["sha256"] for e in pack.file_manifest(stage) if e["name"] != "SHA256SUMS"}
    if observed != manifest or len(manifest) != evidence["file_count"]:
        raise ValueError("Extracted member set or SHA-256 mismatch")
    for name, rel in evidence["entrypoints"].items():
        safe_relative(rel)
        path = stage / rel
        pack.architecture(path, evidence["target"])
        if system != "windows" and not path.stat().st_mode & stat.S_IXUSR:
            raise ValueError(f"Extracted {name} lacks executable permission")
    if system == "macos":
        app = stage / "PlyBridge.app"
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        subprocess.run(["plutil", "-lint", str(app / "Contents" / "Info.plist")], check=True)
    elif system == "linux":
        for rel in evidence["entrypoints"].values():
            if "not found" in pack.cmd("ldd", str(stage / rel)):
                raise ValueError("Missing packaged native library")
    else:
        if pack.windows_subsystem(stage / evidence["entrypoints"]["desktop"]) != 2:
            raise ValueError("Packaged Windows desktop is not graphical")
        for key in ("cli", "brett"):
            if pack.windows_subsystem(stage / evidence["entrypoints"][key]) != 3:
                raise ValueError("Packaged Windows command-line program is not console subsystem")
    cli = stage / evidence["entrypoints"]["cli"]
    if pack.VERSION not in pack.cmd(str(cli), "--version", cwd=stage):
        raise ValueError("Extracted CLI version mismatch")
    if pack.digest(stage / "PlyBridge-source.tar.gz") != evidence["source_archive_sha256"]:
        raise ValueError("Included source archive hash mismatch")
    return {"commit": evidence["commit"], "archive_sha256": evidence["archive_sha256"], "target": evidence["target"], "exact_files_verified": len(manifest), "entrypoints": {key: str(stage / rel) for key, rel in evidence["entrypoints"].items()}, "archive_readback": "passed"}

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--extract", type=Path, required=True)
    args = p.parse_args()
    report = verify_archive(args.output.resolve(), args.extract.resolve())
    # Absolute paths must be used only for this runner's smoke command, never
    # included in distributable evidence. Keep the package receipt portable.
    portable = {**report, "entrypoints": json.loads((args.output / "package-evidence.json").read_text(encoding="utf-8"))["entrypoints"]}
    (args.output / "archive-readback.json").write_text(json.dumps(portable, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(portable, indent=2))
