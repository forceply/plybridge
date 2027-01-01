#!/usr/bin/env python3
"""Record exact reachable app dependency notices from checksum-verified Cargo archives.

No downloads, guessed license text, or asset copying. A separate MIT Brett
helper keeps its own independent inventory. Requires Python 3.11+.
"""
import argparse
from collections import defaultdict, deque
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tarfile
import tomllib
from urllib.parse import parse_qsl, urlsplit

ROOTS = {"plybridge-cli", "plybridge-desktop"}
LOCAL = ROOTS | {"plybridge-conversion"}
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MAX_NOTICE = 2 * 1024 * 1024
MAX_PACKAGE_NOTICES = 16 * 1024 * 1024
MAX_INVENTORY = 64 * 1024 * 1024
SHA256 = re.compile(r"^[a-f0-9]{64}$")
SHA1 = re.compile(r"^[a-f0-9]{40}$")
SAFE_PART = re.compile(r"^[A-Za-z0-9_.+\-]+$")
NOTICE_NAME = re.compile(
    r"^(?:licen[cs]e|copying|copyright|notice|unlicense|third[-_ ]?party[-_ ]?notices?|"
    r"third[-_ ]?party[-_ ]?licen[cs]es?|patents|authors)(?:[-_. ].*)?$", re.I
)
TEXT_SUFFIXES = {"", ".txt", ".md", ".rst", ".markdown", ".html", ".htm", ".text"}
PRIMARY_QUALIFIER = re.compile(
    r"^(?:mit|apache(?:[-_. ]?2(?:[-_. ]?0)?)?|isc|bsd(?:[-_. ]?[234](?:[-_. ]?clause)?)?|"
    r"0bsd|cc0|unicode|mpl(?:[-_. ]?2(?:[-_. ]?0)?)?|gpl(?:[-_. ]?[23](?:[-_. ]?0)?)?|"
    r"lgpl(?:[-_. ]?[23](?:[-_. ]?[01])?)?|zlib|wtfpl|bsl(?:[-_. ]?1(?:[-_. ]?0)?)?|"
    r"ofl(?:[-_. ]?1(?:[-_. ]?1)?)?|unlicense|artistic(?:[-_. ]?2(?:[-_. ]?0)?)?)$", re.I
)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def sha_file(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def run(*args, cwd):
    # Decode in the calling thread. Windows subprocess text-mode reader
    # threads can swallow UnicodeDecodeError and leave stdout unset.
    return subprocess.check_output(args, cwd=cwd, stderr=subprocess.PIPE).decode(
        "utf-8", errors="strict"
    ).strip()


def safe_relative(value):
    # Never materialize tar paths supplied by a package. Use safe relative
    # names even on Windows, and refuse aliases/escaping names.
    p = PurePosixPath(value)
    if (
        p.is_absolute()
        or not p.parts
        or any(part in {".", ".."} or ":" in part or "\\" in part for part in p.parts)
    ):
        raise ValueError(f"unsafe relative path: {value!r}")
    return p


def is_notice(p):
    n = p.name
    suffix = p.suffix.lower()
    # Dotted attribution suffixes (LICENSE.chromium, LICENSE.cbh2pgn)
    # are legitimate, but do not harvest code/config merely because a
    # module name happens to describe licensing.
    if suffix in {".rs", ".c", ".h", ".cc", ".cpp", ".hpp", ".py", ".js", ".ts",
                  ".json", ".toml", ".yaml", ".yml", ".lock", ".svg", ".png",
                  ".jpg", ".jpeg", ".gif", ".webp", ".ttf", ".otf", ".woff",
                  ".woff2", ".pdf", ".zip", ".gz", ".dll", ".so", ".dylib",
                  ".a", ".lib", ".exe"}:
        return False
    if NOTICE_NAME.match(n):
        return True
    # Package legal-text directories can use attribution-prefixed names,
    # e.g. licenses/ChessDB-NOTICE.txt. Still require a legal marker.
    return (suffix in TEXT_SUFFIXES and
            any(part.casefold() in {"licenses", "licences", "notices", "copyrights"}
                for part in p.parts[:-1]) and
            bool(re.search(r"(?:license|licence|notice|copying|copyright|patents|authors)", n, re.I)))


def primary_name(p):
    if len(p.parts) != 1:
        return False
    name = p.name
    if p.suffix.lower() in TEXT_SUFFIXES - {""}:
        name = p.stem
    name = name.lower()
    if name in {"license", "licence", "copying", "unlicense"}:
        return True
    m = re.match(r"^(?:licen[cs]e|copying)[-_. ](.+)$", name)
    return bool(m and PRIMARY_QUALIFIER.fullmatch(m.group(1)))


def check_text(data, identity):
    if not data or len(data) > MAX_NOTICE or b"\x00" in data:
        raise ValueError(f"{identity}: missing, oversized, or binary legal text")
    try:
        data.decode("utf-8-sig")
    except UnicodeDecodeError as exc:
        raise ValueError(f"{identity}: non-UTF-8 legal text requires reviewed evidence") from exc


def primary_complete(data):
    # A license statement or SPDX token is not a license text. This does
    # not certify legal sufficiency; only screen out short/pointer-only files.
    return len(data.strip()) >= 128 and len(data.split()) >= 20


def lock_key(pkg):
    return (pkg["name"], pkg["version"], pkg.get("source"))


def workspace_revision(root):
    # Git emits forward-slash paths on Windows while pathlib renders
    # native separators. Compare underlying directory identity, not text.
    git_root = Path(run("git", "rev-parse", "--show-toplevel", cwd=root)).resolve(strict=True)
    if not git_root.samefile(root.resolve(strict=True)):
        raise ValueError("source root must be exact Git checkout")
    revision = run("git", "rev-parse", "HEAD", cwd=root)
    if not SHA1.fullmatch(revision):
        raise ValueError("unexpected Git commit ID")
    dirty = run("git", "status", "--porcelain", "--untracked-files=normal", cwd=root)
    if dirty:
        raise ValueError(f"source checkout is dirty; exact source manifest refused:\n{dirty}")
    lock = root / "Cargo.lock"
    if not lock.is_file():
        raise ValueError("missing Cargo.lock")
    return revision, sha_file(lock)


def reachable_graph(meta):
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    roots = [
        pid for pid in meta["workspace_members"]
        if packages[pid]["name"] in ROOTS
    ]
    if len(roots) != len(ROOTS) or {packages[p]["name"] for p in roots} != ROOTS:
        raise ValueError("exact app CLI/desktop roots not present in workspace")
    reached = set()
    q = deque(roots)
    while q:
        pid = q.popleft()
        if pid in reached:
            continue
        reached.add(pid)
        for dep in nodes[pid]["deps"]:
            # Target-filtered metadata roots exclude dev-only edges; build
            # dependencies and proc macros are deliberately included.
            if any(kind.get("kind") in (None, "normal", "build") for kind in dep["dep_kinds"]):
                q.append(dep["pkg"])
    return {pid: packages[pid] for pid in reached}, nodes


def exact_tree_ids(tree, packages):
    aliases = defaultdict(list)
    for p in packages.values():
        aliases[(p["name"], p["version"])].append(p["id"])
    found = set()
    for line in tree.splitlines():
        if not line.strip():
            continue
        m = re.match(r"^\s*([A-Za-z0-9_.+\-]+) v([^\s]+)(?:\s.*)?$", line)
        if not m:
            raise ValueError(f"unrecognized cargo tree package line: {line[:100]}")
        candidates = aliases[m.groups()]
        if len(candidates) != 1:
            raise ValueError(f"tree package missing or ambiguous in target metadata: {m.groups()}")
        found.add(candidates[0])
    if not found:
        raise ValueError("empty Cargo tree")
    return found


def collect_archive(package, locked_checksum, cargo_home, grant=None):
    name, version = package["name"], package["version"]
    if not SAFE_PART.fullmatch(name) or not SAFE_PART.fullmatch(version):
        raise ValueError("invalid registry package identity")
    # Metadata path identifies the exact resolved registry cache; source
    # bytes are read directly from the locked .crate archive, not writable
    # expanded source directories.
    src = Path(package["manifest_path"]).parent
    bucket = src.parent.name
    if src.name != f"{name}-{version}" or src.parent.parent.name != "src":
        raise ValueError("unexpected registry source directory")
    archive = cargo_home / "registry" / "cache" / bucket / f"{name}-{version}.crate"
    if not archive.is_file() or archive.is_symlink():
        raise ValueError("locked registry archive not present in Cargo cache")
    if not SHA256.fullmatch(locked_checksum or "") or sha_file(archive) != locked_checksum:
        raise ValueError("registry archive checksum differs from Cargo.lock")
    declared = package.get("license_file")
    declared = safe_relative(declared) if declared else None
    found, primary, vcs, total = {}, False, None, 0
    grant_members = {}
    grant_seen = set()
    if grant is not None:
        for proof in grant["grant_files"]:
            path = str(safe_relative(proof["archive_path"]))
            if path in grant_members:
                raise ValueError("duplicate canonical-license grant evidence path")
            grant_members[path] = proof
    with tarfile.open(archive, mode="r|gz") as tar:
        for member in tar:
            p = safe_relative(member.name)
            if not p.parts or p.parts[0] != src.name:
                raise ValueError("unexpected .crate archive path prefix")
            if len(p.parts) == 1:
                continue
            relative = PurePosixPath(*p.parts[1:])
            is_declared = relative == declared
            proof = grant_members.get(str(relative))
            if proof:
                if str(relative) in grant_seen or not member.isfile():
                    raise ValueError("duplicate or non-regular canonical-license grant")
                reader = tar.extractfile(member)
                if proof.get("first_lines") is not None:
                    n = proof["first_lines"]
                    if not isinstance(n, int) or not 1 <= n <= 32:
                        raise ValueError("invalid source license header bound")
                    # Read only the exact reviewed lines; not entire source.
                    lines = reader.read(65536).splitlines(keepends=True)[:n]
                    if len(lines) != n or any(not line.startswith(b"//") for line in lines):
                        raise ValueError("source license header is not the reviewed comment block")
                    data = b"".join(lines)
                    if b"Copyright" not in data or b"Apache License, Version 2.0" not in data:
                        raise ValueError("source license header no longer has exact grant/attribution")
                else:
                    if member.size > MAX_NOTICE:
                        raise ValueError("archived grant evidence exceeds bounded text size")
                    data = reader.read(MAX_NOTICE + 1)
                if not SHA256.fullmatch(proof["sha256"]) or sha(data) != proof["sha256"]:
                    raise ValueError("locked archive publisher grant evidence changed")
                check_text(data, str(relative))
                if relative == PurePosixPath("Cargo.toml"):
                    manifest = tomllib.loads(data.decode("utf-8-sig"))["package"]
                    if (manifest.get("name"), manifest.get("version"), manifest.get("license")) != (
                        package["name"], package["version"], grant["spdx"]
                    ):
                        raise ValueError("locked archive publisher license declaration mismatch")
                key = "grant/" + str(safe_relative(proof["output"]))
                if any(k.casefold() == key.casefold() for k in found):
                    raise ValueError("aliased canonical grant output")
                found[key] = (data, {"kind": proof["kind"], "archive_path": member.name,
                                   "first_lines": proof.get("first_lines")})
                grant_seen.add(str(relative))
                total += len(data)
                continue
            if relative == PurePosixPath(".cargo_vcs_info.json"):
                if not member.isfile() or member.size > 65536:
                    raise ValueError("invalid registry VCS receipt")
                vcs = json.load(tar.extractfile(member))
                continue
            if not is_declared and not is_notice(relative):
                continue
            if member.isdir():
                # e.g. "licenses" directory; its textual files are scanned.
                if is_declared:
                    raise ValueError("declared license_file is a directory")
                continue
            if not member.isfile() or member.size > MAX_NOTICE:
                raise ValueError(f"invalid legal-text archive member: {relative}")
            data = tar.extractfile(member).read(MAX_NOTICE + 1)
            check_text(data, str(relative))
            key = str(relative)
            if key in found or any(k.casefold() == key.casefold() for k in found):
                raise ValueError(f"duplicate/aliased legal-text member: {relative}")
            total += len(data)
            if total > MAX_PACKAGE_NOTICES:
                raise ValueError("package legal-text budget exceeded")
            found[key] = (data, {"kind": "registry-archive", "archive_path": member.name})
            primary |= (is_declared or primary_name(relative)) and primary_complete(data)
    if declared is not None and str(declared) not in found:
        raise ValueError("declared license_file missing from locked archive")
    if grant is not None and grant_seen != set(grant_members):
        raise ValueError("incomplete exact publisher grant evidence")
    if vcs is not None:
        git = vcs.get("git", {})
        commit = git.get("sha1")
        if not SHA1.fullmatch(commit or ""):
            raise ValueError("invalid registry VCS revision")
        path_in_vcs = vcs.get("path_in_vcs", "")
        if not isinstance(path_in_vcs, str):
            raise ValueError("invalid registry VCS path")
        if path_in_vcs:
            safe_relative(path_in_vcs)
        vcs = {"git": {"sha1": commit, "dirty": bool(git.get("dirty", False))},
               "path_in_vcs": path_in_vcs}
    return found, primary, vcs, {
        "kind": "registry",
        "source": REGISTRY,
        "archive_url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
        "archive_sha256": locked_checksum,
        "archive_checksum_verified": True,
    }


def clean_public_url(url):
    parts = urlsplit(url)
    if parts.scheme != "https" or not parts.hostname or parts.username or parts.password:
        raise ValueError("non-public/credentialed Git source URL not admitted")
    if any(key not in {"branch", "tag", "rev"} for key, _ in parse_qsl(parts.query)):
        raise ValueError("unrecognized query parameter in Git source/evidence URL")
    return url


def collect_git(package, source, root):
    url, sep, revision = source.removeprefix("git+").rpartition("#")
    if not sep or not SHA1.fullmatch(revision):
        raise ValueError("Git dependency lacks exact commit")
    clean_public_url(url)
    src = Path(package["manifest_path"]).parent.resolve()
    checkout = Path(run("git", "rev-parse", "--show-toplevel", cwd=src)).resolve()
    if checkout == root or run("git", "rev-parse", "HEAD", cwd=checkout) != revision:
        raise ValueError("Git dependency worktree revision mismatch")
    if run("git", "status", "--porcelain", "--untracked-files=normal", cwd=checkout):
        raise ValueError("Git dependency worktree is dirty")
    # Git tracked names only; no arbitrary files or generated assets.
    package_path = src.relative_to(checkout)
    listing = subprocess.check_output(
        ["git", "ls-files", "-z", "--", "."], cwd=src
    ).decode("utf-8").split("\0")
    declared = package.get("license_file")
    declared = safe_relative(declared) if declared else None
    found, primary, total = {}, False, 0
    for text in listing:
        if not text:
            continue
        rel = safe_relative(text)
        is_declared = rel == declared
        if not is_declared and not is_notice(rel):
            continue
        file = src / rel
        if not file.is_file() or file.is_symlink() or not file.resolve().is_relative_to(src):
            raise ValueError(f"invalid Git legal-text path: {rel}")
        data = file.read_bytes()
        check_text(data, str(rel))
        total += len(data)
        if total > MAX_PACKAGE_NOTICES:
            raise ValueError("package legal-text budget exceeded")
        if any(k.casefold() == str(rel).casefold() for k in found):
            raise ValueError("aliased Git legal-text member")
        found[str(rel)] = (data, {"kind": "git", "source_path": (package_path / rel).as_posix(), "commit": revision})
        primary |= (is_declared or primary_name(rel)) and primary_complete(data)
    if declared is not None and str(declared) not in found:
        raise ValueError("declared Git license_text missing")
    return found, primary, {"git": {"sha1": revision}, "path_in_vcs": package_path.as_posix()}, {
        "kind": "git", "source": source, "repository_url": url, "git_commit": revision,
    }


def collect_local(package, root, revision):
    name = package["name"]
    src = Path(package["manifest_path"]).parent.resolve()
    if name not in LOCAL or src != root / "crates" / name.removeprefix("plybridge-"):
        raise ValueError("unexpected local dependency; no implicit source provenance")
    if package.get("license") != "GPL-3.0-or-later":
        raise ValueError("workspace app license changed")
    license_path = root / "LICENSE"
    if license_path.is_symlink():
        raise ValueError("workspace LICENSE is a symlink")
    data = license_path.read_bytes()
    check_text(data, "workspace LICENSE")
    if not primary_complete(data):
        raise ValueError("workspace license text appears incomplete")
    return {
        "LICENSE": (data, {"kind": "workspace", "source_path": "LICENSE", "commit": revision})
    }, True, {"git": {"sha1": revision}}, {
        "kind": "workspace", "source": None,
        "path": src.relative_to(root).as_posix(), "git_commit": revision,
    }


def load_overrides(root):
    path = root / "scripts/preview/license-evidence/overrides.json"
    if not path.is_file():
        return {}
    obj = json.loads(path.read_text(encoding="utf-8"))
    out = {}
    for item in obj:
        key = (item["name"], item["version"], item["source"], item["archive_sha256"])
        if key in out:
            raise ValueError("duplicate exact license evidence key")
        out[key] = item
    return out


def canonical_grants(root):
    path = root / "scripts/preview/license-evidence/canonical-apache-grants.json"
    if not path.is_file():
        return {}
    out = {}
    for item in json.loads(path.read_text(encoding="utf-8")):
        key = (item["name"], item["version"], item["source"], item["archive_sha256"])
        if key in out:
            raise ValueError("duplicate canonical-license publisher grant")
        # Explicit historical Cargo slash is a dual-license alternative.
        if item["chosen_license"] != "Apache-2.0" or item["spdx"] not in {
            "Apache-2.0", "MIT/Apache-2.0", "MIT OR Apache-2.0"
        } or item["canonical_url"] != "https://www.apache.org/licenses/LICENSE-2.0.txt":
            raise ValueError("canonical license option is not explicitly granted by publisher")
        out[key] = item
    return out


def apply_canonical_grant(root, package, grant, found):
    if package.get("license") != grant["spdx"] or "grant/Cargo.toml" not in found:
        raise ValueError("canonical-license publisher grant does not match package")
    evidence_root = root / "scripts/preview/license-evidence"
    p = evidence_root / safe_relative(grant["canonical_path"])
    if not p.is_file() or p.is_symlink() or not p.resolve().is_relative_to(evidence_root):
        raise ValueError("missing authoritative canonical license")
    text = p.read_bytes()
    if not SHA256.fullmatch(grant["canonical_sha256"]) or sha(text) != grant["canonical_sha256"]:
        raise ValueError("canonical license checksum mismatch")
    if (not primary_complete(text) or b"Apache License" not in text
            or b"END OF TERMS AND CONDITIONS" not in text):
        raise ValueError("canonical Apache text appears incomplete")
    check_text(text, "canonical Apache license")
    key = "canonical/Apache-2.0.txt"
    if key in found:
        raise ValueError("duplicate canonical license output")
    found[key] = (text, {"kind": "authoritative-standard-license",
                         "url": grant["canonical_url"], "chosen_license": "Apache-2.0",
                         "reason": grant["reason"],
                         "not_an_upstream_package_file": True})
    return True


def apply_overrides(root, package, source_info, vcs, overrides, found, primary):
    """Reviewable, checked-in exact official source evidence only.

    A fallback is tied to locked package version/checksum, crate VCS revision,
    pinned official HTTPS URL and notice bytes. No automatic fetching.
    """
    key = (package["name"], package["version"], package.get("source"), source_info.get("archive_sha256"))
    item = overrides.get(key)
    if not item:
        return primary
    if package.get("license") != item["spdx"]:
        raise ValueError("license evidence SPDX mismatch")
    revision = item["vcs_commit"]
    if (not SHA1.fullmatch(revision) or not vcs
            or vcs.get("git", {}).get("sha1") != revision
            or vcs.get("git", {}).get("dirty")):
        raise ValueError("license evidence VCS mismatch or dirty registry source")
    evidence_root = root / "scripts/preview/license-evidence"
    for notice in item["files"]:
        origin = clean_public_url(notice["url"])
        # Official upstream link pins the exact reviewed VCS commit.
        if revision not in origin:
            raise ValueError("license evidence URL lacks pinned package revision")
        file = evidence_root / safe_relative(notice["path"])
        if not file.is_file() or file.is_symlink() or not file.resolve().is_relative_to(evidence_root):
            raise ValueError("missing or escaping pinned upstream notice")
        data = file.read_bytes()
        if not SHA256.fullmatch(notice["sha256"]) or sha(data) != notice["sha256"]:
            raise ValueError("upstream notice checksum mismatch")
        check_text(data, str(file.relative_to(evidence_root)))
        output = "upstream/" + str(safe_relative(notice["output"]))
        if any(k.casefold() == output.casefold() for k in found):
            raise ValueError("duplicate upstream notice destination")
        found[output] = (data, {
            "kind": "pinned-upstream",
            "url": origin, "git_commit": revision,
            "reason": notice["reason"],
        })
        if notice.get("primary"):
            if not primary_complete(data):
                raise ValueError("upstream primary license appears incomplete")
            primary = True
    return primary


def historical_objc2_grants(root):
    path = root / "scripts/preview/license-evidence/historical-objc2-clarifications.json"
    if not path.is_file():
        return {}
    result = {}
    for item in json.loads(path.read_text(encoding="utf-8")):
        key = (item["name"], item["version"], item["source"], item["archive_sha256"])
        if key in result or item["source"] != REGISTRY:
            raise ValueError("duplicate or nonregistry objc2 grant")
        expected = {"MIT": "MIT", "Zlib OR Apache-2.0 OR MIT": "Apache-2.0"}
        if expected.get(item["spdx"]) != item["chosen_license"]:
            raise ValueError("objc2 chosen license not expressly granted")
        result[key] = item
    return result


def apply_historical_objc2_grant(root, package, grant, vcs, found):
    """Preserve pinned publisher grant plus authentic earlier/later legal terms.

    The later upstream correction added full texts without changing the
    license choices. Explicitly label history; never present it as legal
    text that was physically in the exact prior release.
    """
    if (package.get("license") != grant["spdx"] or "grant/Cargo.toml" not in found
            or not vcs or vcs.get("git", {}).get("sha1") != grant["vcs_commit"]
            or vcs.get("git", {}).get("dirty")):
        raise ValueError("objc2 clarification does not match exact publisher grant")
    pinned = found.get("upstream/LICENSE.md")
    if not pinned or sha(pinned[0]) != "7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54":
        raise ValueError("missing exact objc2 pinned licensing scope/SDK caveat")
    files = [
        ("4fc083f1c6d6784577e38b0ee8dbd344481e2fd2", "LICENSE.txt",
         "e353f37b12aefbb9f9b29490e837cfee05d9bda70804b3562839a3285c1df1e5",
         "earlier-upstream-original-mit-attribution"),
        ("ee9a7ada2131f5944b8750428e265c15632f2a19", "LICENSE-MIT.txt",
         "f6a2e783669a0dd7a2c3b8a4f76db40ae49033e66e1bdc30f3aa25fe5577b070",
         "later-upstream-missing-license-text-correction"),
        ("ee9a7ada2131f5944b8750428e265c15632f2a19", "LICENSE.md",
         "e489d07e5496be274efcbeaa31ce7267779e3fe3fbf2d6195d74750d7e9ac288",
         "later-upstream-missing-license-text-correction")
    ]
    if grant["chosen_license"] == "Apache-2.0":
        files.extend([
            ("ee9a7ada2131f5944b8750428e265c15632f2a19", "LICENSE-APACHE.txt",
             "0c9a5f6fe28e27015e12506ffe58c9e007cead169af9670ec15c1df0d14e4f2a",
             "later-upstream-missing-license-text-correction"),
            ("ee9a7ada2131f5944b8750428e265c15632f2a19", "LICENSE-ZLIB.txt",
             "fced3e7fedc235fa83ed0108b0df74d86b435d06436356f46917a903cbadd80a",
             "later-upstream-missing-license-text-correction"),
        ])
    evidence = root / "scripts/preview/license-evidence/madsmtm--objc2"
    for revision, name, checksum, kind in files:
        path = evidence / revision / name
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(evidence):
            raise ValueError("missing authentic objc2 historic legal text")
        data = path.read_bytes()
        if sha(data) != checksum or not primary_complete(data):
            raise ValueError("objc2 historic legal text integrity failure")
        check_text(data, name)
        output = f"history/{revision}/{name}"
        if output in found:
            raise ValueError("duplicate historic objc2 notice output")
        found[output] = (data, {
            "kind": kind, "git_commit": revision,
            "url": f"https://raw.githubusercontent.com/madsmtm/objc2/{revision}/{name}",
            "not_an_exact_version_package_file": True,
            "chosen_license": grant["chosen_license"],
            "clarification_url": "https://github.com/madsmtm/objc2/issues/826",
            "reason": "Maintainer confirmed prior versions' declared licenses and separately corrected omitted license texts. Original historical MIT notice is also preserved. Not an assertion that every possible copyright holder is listed or that Apple SDK terms are resolved.",
        })
    return True


def apply_exact_debian_source_notice(root, package, source_info, found, primary):
    """SeaHash 4.1.0 only: byte-identical official Debian orig archive.

    This is Debian's published copyright record, not an upstream LICENSE
    file. Preserve all original text and the separation of upstream Files: *
    and Debian packaging copyright, not a fabricated MIT header.
    """
    if (package["name"], package["version"]) != ("seahash", "4.1.0"):
        return primary
    expected = "1c107b6f4780854c8b126e228ea8869f4d7b71260f962fefb57b996b8959ba6b"
    if (package.get("source") != REGISTRY or package.get("license") != "MIT"
            or source_info.get("archive_sha256") != expected
            or not source_info.get("archive_checksum_verified")):
        raise ValueError("Debian source corroboration does not match exact registry archive")
    evidence = root / "scripts/preview/license-evidence"
    copyright_sha = "268296361f3ec03e3dfb8a893c35318226119c818f5e8b7866d209e24beda60f"
    dsc_sha = "bc60af49bc098ed417bb8a85bdfe10a1390cb2389a6e5b2130fa0081e8c82f5f"
    def pinned(name, checksum):
        path = evidence / name
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(evidence):
            raise ValueError("missing exact Debian source notice corroboration")
        data = path.read_bytes()
        if sha(data) != checksum:
            raise ValueError("Debian source corroboration checksum mismatch")
        check_text(data, name)
        return data
    copyright = pinned("seahash-4.1.0-debian-copyright.txt", copyright_sha)
    dsc = pinned("seahash-4.1.0-1-debian.dsc", dsc_sha)
    if (f"{expected} 31976 rust-seahash_4.1.0.orig.tar.gz".encode() not in dsc
            or b"Upstream-Name: seahash" not in copyright
            or b"Files: *" not in copyright or b"Files: debian/*" not in copyright
            or b"2019-2021 ticki" not in copyright or b"2019-2021 Tom Almeida" not in copyright
            or b"License: MIT" not in copyright
            or b"Permission is hereby granted" not in copyright
            or b"THE SOFTWARE IS PROVIDED" not in copyright):
        raise ValueError("Debian source notice does not contain exact verified copyright and grant")
    key = "downstream/debian-copyright.txt"
    if key in found:
        raise ValueError("duplicate Debian source corroboration output")
    found[key] = (copyright, {
        "kind": "exact-byte-downstream-source-copyright",
        "url": "https://metadata.ftp-master.debian.org/changelogs/main/r/rust-seahash/rust-seahash_4.1.0-1_copyright",
        "version": "4.1.0-1",
        "not_an_upstream_package_file": True,
        "source_archive_url": "https://deb.debian.org/debian/pool/main/r/rust-seahash/rust-seahash_4.1.0.orig.tar.gz",
        "source_archive_sha256": expected,
        "source_archive_byte_identical_to_registry": True,
        "source_description_url": "https://deb.debian.org/debian/pool/main/r/rust-seahash/rust-seahash_4.1.0-1.dsc",
        "source_description_sha256": dsc_sha,
        "reason": "Official Debian orig.tar.gz is byte-identical to the exact locked crate. Full downstream record separately gives upstream and Debian packaging copyright plus MIT text. DSC digest checked against fetched file; PGP signature not independently verified.",
    })
    return True


def public_package_id(package):
    # Workspace Cargo IDs embed a local filesystem URL. Preserve an exact,
    # deterministic source-qualified identity without leaking host paths.
    source = package.get("source")
    name, version = package["name"], package["version"]
    if not SAFE_PART.fullmatch(name) or not SAFE_PART.fullmatch(version):
        raise ValueError("invalid package output identity")
    if source is None:
        if name not in LOCAL:
            raise ValueError("unexpected local package in app graph")
        source = "workspace"
    elif source.startswith("git+"):
        clean_public_url(source.removeprefix("git+").split("#", 1)[0])
    elif source != REGISTRY:
        raise ValueError("unapproved registry in app graph")
    return f"{source}#{name}@{version}"


def package_notice_slug(package):
    # Name/version plus source-qualified public ID hash prevents collisions.
    identity = public_package_id(package)
    return f"{package['name']}-{package['version']}-{sha(identity.encode())[:12]}"


def inventory(root, output, target, cargo_home, toolchain):
    revision, lock_sha = workspace_revision(root)
    if output.exists() or output.is_symlink():
        raise ValueError("inventory output path must not exist")
    lock_entries = {}
    for package in tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))["package"]:
        key = lock_key(package)
        if key in lock_entries:
            raise ValueError(f"duplicate lock package identity: {key[:2]}")
        lock_entries[key] = package
    cargo = ["cargo", "+" + toolchain]
    meta = json.loads(run(*cargo, "metadata", "--offline", "--locked",
                          "--format-version", "1", "--filter-platform", target,
                          "--manifest-path", str(root / "Cargo.toml"), cwd=root))
    reachable, nodes = reachable_graph(meta)
    tree = run(*cargo, "tree", "--offline", "--locked", "--target", target,
               "-p", "plybridge-cli", "-p", "plybridge-desktop", "--edges", "normal,build",
               "--prefix", "none", "--format", "{p}", cwd=root)
    exact = exact_tree_ids(tree, reachable)
    # Cargo metadata can include dev-unified optional features; only packages
    # in the same selected-root normal/build target tree are admitted.
    extra = sorted(public_package_id(reachable[pid]) for pid in set(reachable) - exact)
    overrides = load_overrides(root)
    canonical = canonical_grants(root)
    historical = historical_objc2_grants(root)
    problems, staged, packages, sources, total = [], [], [], [], 0
    for pid in sorted(exact):
        package = reachable[pid]
        name = package["name"]
        version = package["version"]
        ident = f"{name} {version}"
        try:
            lock = lock_entries.get(lock_key(package))
            if lock is None:
                raise ValueError("exact identity missing from Cargo.lock")
            source = package.get("source")
            key = (name, version, source, lock.get("checksum"))
            grant = canonical.get(key)
            historical_grant = historical.get(key)
            if grant is not None and historical_grant is not None:
                raise ValueError("conflicting publisher grant evidence")
            if source == REGISTRY:
                found, primary, vcs, source_info = collect_archive(
                    package, lock.get("checksum"), cargo_home, grant or historical_grant
                )
            elif source and source.startswith("git+"):
                found, primary, vcs, source_info = collect_git(package, source, root)
            elif source is None:
                found, primary, vcs, source_info = collect_local(package, root, revision)
            else:
                raise ValueError("non-crates.io registry source not admitted")
            primary = apply_overrides(root, package, source_info, vcs, overrides, found, primary)
            if grant is not None:
                primary = apply_canonical_grant(root, package, grant, found)
                source_info["documented_license_choice"] = grant["chosen_license"]
            if historical_grant is not None:
                primary = apply_historical_objc2_grant(root, package, historical_grant, vcs, found)
                source_info["documented_license_choice"] = historical_grant["chosen_license"]
            primary = apply_exact_debian_source_notice(root, package, source_info, found, primary)
            if not found or not primary:
                raise ValueError("no complete package primary license text; exact pinned official evidence required")
            spdx = package.get("license")
            if not spdx and not package.get("license_file"):
                raise ValueError("package license metadata missing")
            slug = package_notice_slug(package)
            files = []
            for relative, (data, provenance) in sorted(found.items()):
                safe_relative(relative)
                total += len(data)
                if total > MAX_INVENTORY:
                    raise ValueError("total legal-text budget exceeded")
                path = f"notices/{slug}/{relative}"
                if set(provenance) & {"path", "sha256", "bytes"}:
                    raise ValueError("legal-text provenance shadows manifest fields")
                files.append({
                    **provenance, "path": path, "sha256": sha(data), "bytes": len(data)
                })
                staged.append((path, data))
            packages.append({
                "id": public_package_id(package), "name": name, "version": version, "spdx": spdx,
                "license_file": package.get("license_file"), "files": files,
            })
            sources.append({
                "id": public_package_id(package), "name": name, "version": version,
                **source_info, "registry_vcs": vcs if source == REGISTRY else None,
                "metadata_resolved_features": sorted(nodes[pid].get("features", [])),
            })
        except (OSError, ValueError, KeyError, tarfile.TarError, json.JSONDecodeError) as exc:
            problems.append({"package": ident, "error": str(exc)})
    if problems:
        # No inventory directory or success manifest exists on an audit failure.
        raise ValueError(json.dumps({
            "error": "dependency legal-text inventory blocked",
            "target": target, "reachable_packages": len(exact),
            "audited_packages": len(packages), "problems": problems,
        }, indent=2))
    if workspace_revision(root) != (revision, lock_sha):
        raise ValueError("project revision or lock changed during inventory")
    output.mkdir(parents=False, exist_ok=False)
    for path, data in staged:
        dest = output / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as stream:
            stream.write(data)
    source_manifest = {
        "schema_version": 1, "target": target, "toolchain": toolchain,
        "source_git_commit": revision, "cargo_lock_sha256": lock_sha,
        "roots": sorted(ROOTS), "dependency_edges": ["normal", "build"],
        "graph_selection": "Cargo tree selected roots/target normal+build; target-filtered Cargo metadata exact identities",
        "metadata_only_excluded": extra,
        "sources": sources,
        "disclaimer": "Registry checksums verified against cached .crate; metadata features may be broader than compiler units. System libraries and separately built MIT helper require separate inventory.",
    }
    (output / "source-manifest.json").write_text(json.dumps(source_manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    # Completion marker written last. Packager must reject partial or missing inventories.
    packages_manifest = {
        "schema_version": 1, "target": target, "source_git_commit": revision,
        "cargo_lock_sha256": lock_sha, "package_count": len(packages),
        "notice_count": len(staged),
        "source_manifest_sha256": sha_file(output / "source-manifest.json"),
        "packages": packages,
    }
    (output / "packages.json").write_text(json.dumps(packages_manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"Preserved {len(staged)} exact legal-text files for {len(packages)} app packages ({target}).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, help="Explicit Rust target triple")
    parser.add_argument("--output", required=True, type=Path, help="New inventory directory")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--toolchain", default="1.100.1")
    parser.add_argument("--cargo-home", type=Path, default=None)
    args = parser.parse_args()
    import os
    cargo_home = (args.cargo_home or Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))).resolve()
    try:
        if not SAFE_PART.fullmatch(args.target) or not SAFE_PART.fullmatch(args.toolchain):
            raise ValueError("invalid target/toolchain")
        inventory(args.root.resolve(), args.output.absolute(), args.target, cargo_home, args.toolchain)
    except subprocess.CalledProcessError as exc:
        # The caller's build should populate the exact target cache first.
        print(f"License inventory command failed ({exc.returncode}): {exc.stderr}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError) as exc:
        print(str(exc), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
