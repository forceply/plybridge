"""Build a local, nonpublishing preview archive from exact native release binaries.

The caller must supply already-qualified app and separate MIT helper notice inventories.
No installer, network, registration, signing identity, release upload or credential use.
"""
from __future__ import annotations
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import plistlib
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
VERSION = "0.1.0"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("linux", 62),
    "aarch64-unknown-linux-gnu": ("linux", 183),
    "aarch64-apple-darwin": ("macos", "arm64"),
    "x86_64-apple-darwin": ("macos", "x86_64"),
    "x86_64-pc-windows-msvc": ("windows", 0x8664),
    "aarch64-pc-windows-msvc": ("windows", 0xAA64),
}


def cmd(*args: str, cwd: Path = ROOT) -> str:
    return subprocess.check_output(args, cwd=cwd, encoding="utf-8", errors="strict").strip()


def digest(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            h.update(chunk)
    return h.hexdigest()


def regular(path: Path) -> Path:
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Not a regular admitted file: {path.name}")
    return path


def architecture(path: Path, target: str) -> str:
    system, expected = TARGETS[target]
    with regular(path).open("rb") as f:
        head = f.read(64)
        if system == "windows":
            if head[:2] != b"MZ" or len(head) != 64:
                raise ValueError(f"Invalid PE header: {path.name}")
            offset = struct.unpack_from("<I", head, 60)[0]
            if offset > 1024 * 1024:
                raise ValueError(f"Invalid PE offset: {path.name}")
            f.seek(offset)
            pe = f.read(6)
            if pe[:4] != b"PE\0\0" or len(pe) != 6:
                raise ValueError(f"Invalid PE signature: {path.name}")
            actual = struct.unpack_from("<H", pe, 4)[0]
        elif system == "linux":
            if head[:4] != b"\x7fELF" or len(head) < 20 or head[4:6] != b"\x02\x01":
                raise ValueError(f"Not little-endian 64-bit ELF: {path.name}")
            actual = struct.unpack_from("<H", head, 18)[0]
        else:
            actual = cmd("lipo", "-archs", str(path))
    if actual != expected:
        raise ValueError(f"Architecture mismatch: {path.name}: expected {expected}, got {actual}")
    return str(actual)


def windows_subsystem(path: Path) -> int:
    with regular(path).open("rb") as f:
        head = f.read(64)
        if len(head) != 64 or head[:2] != b"MZ":
            raise ValueError("Not a PE executable")
        offset = struct.unpack_from("<I", head, 60)[0]
        if offset > 1024 * 1024:
            raise ValueError("Invalid PE offset")
        f.seek(offset + 24)
        optional = f.read(70)
        if len(optional) != 70 or struct.unpack_from("<H", optional)[0] != 0x20B:
            raise ValueError("Expected PE32+ executable")
        return struct.unpack_from("<H", optional, 68)[0]


def copy_inventory(src: Path, dest: Path, *, target: str, commit: str, helper: bool) -> None:
    """Verify the exact claimed notice set; never copy unclaimed or special files."""
    if src.is_symlink() or not src.is_dir():
        raise ValueError("Missing exact license inventory")
    manifest = json.loads(regular(src / "packages.json").read_text(encoding="utf-8"))
    claimed = {"packages.json"}
    if helper:
        if not isinstance(manifest, list) or not manifest:
            raise ValueError("Missing standalone helper package notices")
        entries = manifest
        helper_lock = tomllib.loads((ROOT / "drivers" / "brett" / "Cargo.lock").read_text(encoding="utf-8"))
        lock_entries = {(x["name"], x["version"]): x for x in helper_lock["package"]}
        if set(lock_entries) != {(x["name"], x["version"]) for x in entries}:
            raise ValueError("Standalone notices do not match exact helper lock")
        helper_sources = []
        for package in entries:
            identity = f"{package['name']}-{package['version']}"
            locked = lock_entries[(package["name"], package["version"])]
            for file in package["files"]:
                file["path"] = f"{identity}/{file['name']}"
            source = locked.get("source")
            item = {"name": package["name"], "version": package["version"], "source": source}
            if source and source.startswith("registry+"):
                item["archive_sha256"] = locked["checksum"]
                archive_name = f"{package['name']}-{package['version']}.crate"
                cargo_home = Path(os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")))
                archives = (cargo_home / "registry" / "cache").glob(f"*/{archive_name}")
                if not any(p.is_file() and not p.is_symlink() and digest(p) == locked["checksum"] for p in archives):
                    raise ValueError(f"Missing checksum-verified standalone registry archive: {archive_name}")
                item["archive_checksum_verified"] = True
                item["archive_url"] = f"https://static.crates.io/crates/{package['name']}/{archive_name}"
            elif source:
                raise ValueError("Unqualified non-registry helper dependency source")
            else:
                item["git_commit"] = commit
            helper_sources.append(item)
    else:
        if manifest.get("schema_version") != 1 or manifest.get("target") != target or manifest.get("source_git_commit") != commit or manifest.get("cargo_lock_sha256") != digest(ROOT / "Cargo.lock"):
            raise ValueError("Application notice manifest target/commit/lock mismatch")
        sources_file = regular(src / "source-manifest.json")
        if digest(sources_file) != manifest.get("source_manifest_sha256"):
            raise ValueError("Application dependency source manifest hash mismatch")
        sources = json.loads(sources_file.read_text(encoding="utf-8"))
        if sources.get("target") != target or sources.get("source_git_commit") != commit or sources.get("cargo_lock_sha256") != digest(ROOT / "Cargo.lock"):
            raise ValueError("Application source manifest identity mismatch")
        claimed.add("source-manifest.json")
        entries = manifest["packages"]
        if len(entries) != manifest["package_count"] or len({x["id"] for x in entries}) != len(entries) or set(x["id"] for x in entries) != set(x["id"] for x in sources["sources"]):
            raise ValueError("Application package/source manifest identity mismatch")
        if any(x.get("kind") == "registry" and not x.get("archive_checksum_verified") for x in sources["sources"]):
            raise ValueError("Unverified application registry source")
        if sum(len(x["files"]) for x in entries) != manifest["notice_count"]:
            raise ValueError("Application notice count mismatch")
    for package in entries:
        if not package.get("files"):
            raise ValueError("Empty package notice record")
        for file in package["files"]:
            name = file["path"]
            path = PurePosixPath(name)
            if path.is_absolute() or ".." in path.parts or "\\" in name or not path.parts or name in claimed:
                raise ValueError("Unsafe, duplicate or escaped notice path")
            actual = regular(src / path)
            if not actual.resolve().is_relative_to(src.resolve()):
                raise ValueError("Notice escaped inventory root")
            if digest(actual) != file["sha256"] or ("bytes" in file and actual.stat().st_size != file["bytes"]):
                raise ValueError("Notice file byte/hash mismatch")
            claimed.add(name)
    observed = set()
    for p in src.rglob("*"):
        if p.is_symlink() or not (p.is_file() or p.is_dir()):
            raise ValueError("Unexpected inventory entry")
        if p.is_file():
            observed.add(p.relative_to(src).as_posix())
    if observed != claimed:
        raise ValueError("Unclaimed/missing inventory files")
    for name in sorted(claimed):
        path = dest / PurePosixPath(name)
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src / PurePosixPath(name), path)
    if helper:
        (dest / "source-manifest.json").write_text(json.dumps({
            "schema_version": 1, "target": target, "source_git_commit": commit,
            "cargo_lock_sha256": digest(ROOT / "drivers" / "brett" / "Cargo.lock"),
            "source_scope": "Standalone MIT helper, exact reviewed project source and registry lock coordinates",
            "sources": helper_sources,
        }, indent=2) + "\n", encoding="utf-8")


def chmod_executable(path: Path) -> None:
    if os.name != "nt":
        path.chmod(0o755)


def file_manifest(tree: Path) -> list[dict[str, str | int]]:
    files = []
    seen = set()
    for p in sorted(tree.rglob("*")):
        if p.is_symlink() or not (p.is_file() or p.is_dir()):
            raise ValueError("Unexpected package file type")
        if p.is_file():
            name = p.relative_to(tree).as_posix()
            if name.casefold() in seen:
                raise ValueError(f"Case-insensitive package path collision: {name}")
            seen.add(name.casefold())
            if "\n" in name or "\r" in name:
                raise ValueError("Unsafe package member name")
            files.append({"name": name, "bytes": p.stat().st_size, "sha256": digest(p)})
    return files


def create_archive(tree: Path, archive: Path, system: str) -> None:
    if archive.exists():
        raise FileExistsError(archive.name)
    if system == "macos":
        # ditto preserves macOS executable permissions and code signature metadata.
        subprocess.run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(tree), str(archive)], check=True)
    elif system == "windows":
        with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as z:
            for p in sorted(tree.rglob("*")):
                if p.is_file():
                    name = (Path(tree.name) / p.relative_to(tree)).as_posix()
                    info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                    info.compress_type = zipfile.ZIP_DEFLATED
                    info.external_attr = (stat.S_IFREG | 0o644) << 16
                    with p.open("rb") as a, z.open(info, "w", force_zip64=True) as b:
                        shutil.copyfileobj(a, b)
    else:
        with archive.open("xb") as f, gzip.GzipFile(filename="", fileobj=f, mode="wb", mtime=0) as gz, tarfile.open(fileobj=gz, mode="w") as tar:
            def normalized(info: tarfile.TarInfo) -> tarfile.TarInfo:
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                info.mtime = 0
                return info
            tar.add(tree, arcname=tree.name, recursive=True, filter=normalized)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--main-notices", type=Path, required=True)
    parser.add_argument("--brett-notices", type=Path, required=True)
    args = parser.parse_args()
    target = args.target
    system, _ = TARGETS[target]
    actual_system = {"darwin": "macos", "win32": "windows", "linux": "linux"}.get(sys.platform)
    if system != actual_system:
        raise ValueError("Package must be constructed on its native target host")
    compiler = cmd("rustc", "+1.100.1", "-vV")
    if f"host: {target}" not in compiler.splitlines():
        raise ValueError("Compiler native target differs from requested target")
    commit = cmd("git", "rev-parse", "HEAD")
    tree_sha = cmd("git", "rev-parse", "HEAD^{tree}")
    if cmd("git", "diff", "--name-only", "HEAD"):
        raise ValueError("Tracked project source is modified")
    if os.environ.get("GITHUB_SHA") and os.environ["GITHUB_SHA"] != commit:
        raise ValueError("Hosted candidate commit differs from checkout")
    if args.output.exists():
        raise FileExistsError("Preview output root must be newly created")
    args.output.mkdir(parents=True)
    out = args.output.resolve()
    stage = out / "PlyBridge-preview"
    stage.mkdir()
    exe_suffix = ".exe" if system == "windows" else ""
    source_cli = ROOT / "target" / "release" / f"plybridge{exe_suffix}"
    source_desktop = ROOT / "target" / "release" / f"plybridge-desktop{exe_suffix}"
    source_brett = ROOT / "drivers" / "brett" / "target" / "release" / f"brett-format-driver{exe_suffix}"
    for path in (source_cli, source_desktop, source_brett):
        architecture(path, target)
    if system == "windows" and (windows_subsystem(source_desktop) != 2 or any(windows_subsystem(p) != 3 for p in (source_cli, source_brett))):
        raise ValueError("Unexpected Windows graphical/console subsystem")
    if system == "macos":
        app = stage / "PlyBridge.app"
        bin_dir = app / "Contents" / "MacOS"
        license_dir = app / "Contents" / "Resources" / "licenses"
        manifest_dir = app / "Contents" / "Resources"
        bin_dir.mkdir(parents=True)
        manifest_dir.mkdir(parents=True)
        with (app / "Contents" / "Info.plist").open("xb") as f:
            plistlib.dump({
                "CFBundleIdentifier": "com.forceply.plybridge", "CFBundleName": "PlyBridge",
                "CFBundleDisplayName": "PlyBridge", "CFBundleExecutable": "PlyBridge",
                "CFBundlePackageType": "APPL", "CFBundleShortVersionString": VERSION,
                "CFBundleVersion": "1", "NSHighResolutionCapable": True,
                "ForcePlyCandidateCommit": commit,
            }, f, sort_keys=True)
    else:
        bin_dir = stage
        license_dir = stage / "licenses"
        manifest_dir = stage
    license_dir.mkdir(parents=True)
    shutil.copyfile(regular(ROOT / "LICENSE"), license_dir / "PlyBridge-GPL-3.0-or-later.txt")
    copy_inventory(args.main_notices, license_dir / "application-dependencies", target=target, commit=commit, helper=False)
    copy_inventory(args.brett_notices, license_dir / "standalone-brett-helper", target=target, commit=commit, helper=True)
    desktop = bin_dir / f"PlyBridge{exe_suffix}"
    cli = bin_dir / f"plybridge-cli{exe_suffix}"
    brett = bin_dir / f"brett-format-driver{exe_suffix}"
    for original, packaged in ((source_cli, cli), (source_desktop, desktop), (source_brett, brett)):
        shutil.copyfile(original, packaged)
        chmod_executable(packaged)
    source_archive = stage / "PlyBridge-source.tar.gz"
    subprocess.run(["git", "archive", "--format=tar.gz", "--prefix=plybridge-source/", f"--output={source_archive}", commit], cwd=ROOT, check=True)
    source_manifest = {
        "version": VERSION, "preview": True, "commit": commit, "git_tree": tree_sha, "target": target,
        "repository": "https://github.com/forceply/plybridge", "compiler": compiler,
        "cargo_lock_sha256": digest(ROOT / "Cargo.lock"),
        "standalone_brett_lock_sha256": digest(ROOT / "drivers" / "brett" / "Cargo.lock"),
        "application_dependency_manifest_sha256": digest(license_dir / "application-dependencies" / "packages.json"),
        "helper_dependency_manifest_sha256": digest(license_dir / "standalone-brett-helper" / "packages.json"),
        "application_dependency_source_manifest_sha256": digest(license_dir / "application-dependencies" / "source-manifest.json"),
        "helper_dependency_source_manifest_sha256": digest(license_dir / "standalone-brett-helper" / "source-manifest.json"),
        "exact_project_source_archive_sha256": digest(source_archive),
        "build_commands": ["cargo +1.100.1 build --locked --release -p plybridge-cli -p plybridge-desktop", "cargo +1.100.1 build --locked --release --manifest-path drivers/brett/Cargo.toml"],
        "source_scope": "Exact project source archive, published dependency identities and notice inventory. No user inputs. Standalone helper is separate MIT program.",
        "distribution_scope": "Review preview only; no release or notarization claim. Archive records exact produced bytes; compiler and signing output need not be bit-for-bit reproducible across hosts.",
    }
    (manifest_dir / "source-manifest.json").write_text(json.dumps(source_manifest, indent=2) + "\n", encoding="utf-8")
    # Embedded app notices and source manifest must be included before signing.
    if system == "macos":
        for binary in (cli, brett, desktop):
            subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(binary)], check=True)
        subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(app)], check=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        subprocess.run(["plutil", "-lint", str(app / "Contents" / "Info.plist")], check=True)
    elif system == "linux":
        for binary in (cli, brett, desktop):
            linkage = cmd("ldd", str(binary))
            if "not found" in linkage:
                raise ValueError(f"Missing native runtime library: {binary.name}")
    # Actual packaged CLI is executable and has the expected app version.
    if VERSION not in cmd(str(cli), "--version", cwd=stage):
        raise ValueError("Packaged CLI version mismatch")
    instruction = {
        "macos": "Open PlyBridge.app. It is an ad hoc-signed, non-notarized review build; macOS may require your explicit approval. Verify its checksum, do not disable security settings.",
        "windows": "Extract the entire ZIP. Open PlyBridge.exe; keep brett-format-driver.exe beside it. This unsigned review build may show a Windows security warning. Verify checksums and do not disable security settings.",
        "linux": "Extract the complete tar.gz, then run ./PlyBridge from the extracted folder. Tested on the recorded Linux distribution/target; native desktop graphics and system runtime libraries are required. Keep the helper beside the desktop executable.",
    }[system]
    (stage / "READ-ME.txt").write_text(
        f"PlyBridge {VERSION} — native review preview\nCandidate: {commit}\nTarget: {target}\n\n{instruction}\n\n"
        "Open Source, select a fresh destination, then Start conversion. Files stay on your device; existing files are never replaced. Benchmark read and Benchmark queries validate work; More drivers exposes explicit optional reference and writer choices. Invalid or unsupported comparisons are not ranked.\n"
        "The bundled standalone Brett helper is separate MIT software, with its own licenses and source provenance. Optional external CBTool, official Scid and PGN-extract executables are not bundled. Use the included CLI with --help. This preview has not been published as a final release.\n\n"
        "The exact project source archive and dependency identities/notices accompany this preview. The source-manifest files identify exact registry source archives/checksums and build graph; the workspace archive contains the project source and build scripts. SHA256SUMS verifies the extracted package files. For issues, use the public project repository.\n",
        encoding="utf-8",
    )
    files = file_manifest(stage)
    (stage / "SHA256SUMS").write_text("".join(f"{x['sha256']}  {x['name']}\n" for x in files), encoding="utf-8", newline="\n")
    suffix = "tar.gz" if system == "linux" else "zip"
    archive = out / f"PlyBridge-{VERSION}-preview-{commit[:8]}-{target}.{suffix}"
    create_archive(stage, archive, system)
    evidence = {
        "commit": commit, "tree": tree_sha, "target": target, "archive": archive.name,
        "archive_sha256": digest(archive), "archive_bytes": archive.stat().st_size,
        "entrypoints": {"desktop": desktop.relative_to(stage).as_posix(), "cli": cli.relative_to(stage).as_posix(), "brett": brett.relative_to(stage).as_posix()},
        "file_count": len(files), "source_archive_sha256": digest(source_archive),
        "auth_signature": "ad hoc; verified codesign, not notarized" if system == "macos" else "unsigned preview",
    }
    (out / "package-evidence.json").write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")
    (out / f"{archive.name}.sha256").write_text(f"{evidence['archive_sha256']}  {archive.name}\n", encoding="ascii", newline="\n")
    print(json.dumps(evidence, indent=2))

if __name__ == "__main__":
    main()
