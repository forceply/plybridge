#!/usr/bin/env python3
"""Small synthetic safety tests for offline package notice construction."""
import importlib.util
import io
from pathlib import Path, PurePosixPath
import tarfile
import tempfile
import subprocess
import sys
import unittest

spec = importlib.util.spec_from_file_location("license_inventory", Path(__file__).with_name("license-inventory.py"))
inventory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(inventory)


class InventorySafetyTests(unittest.TestCase):
    def test_subprocess_metadata_decodes_utf8_strictly(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            expected = "\u0394\u6a19\u2019"
            code = "import sys; sys.stdout.buffer.write(" + repr(expected.encode("utf-8")) + ")"
            self.assertEqual(inventory.run(sys.executable, "-c", code, cwd=root), expected)
            code = "import sys; sys.stdout.buffer.write(bytes([0x81]))"
            with self.assertRaises(UnicodeDecodeError):
                inventory.run(sys.executable, "-c", code, cwd=root)

    def test_workspace_revision_clean_nested_and_dirty(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name).resolve()
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            lock = root / "Cargo.lock"
            lock.write_text("# synthetic lock\n")
            (root / "nested").mkdir()
            subprocess.run(["git", "add", "Cargo.lock"], cwd=root, check=True)
            subprocess.run(["git", "-c", "user.name=Preview test", "-c",
                            "user.email=preview-test@example.invalid", "-c",
                            "commit.gpgsign=false", "commit", "-qm", "fixture"],
                           cwd=root, check=True)
            revision, checksum = inventory.workspace_revision(root)
            self.assertRegex(revision, r"^[0-9a-f]{40}$")
            self.assertEqual(checksum, inventory.sha_file(lock))
            # Git forward-slash syntax must work on both Windows and Unix.
            self.assertEqual(inventory.workspace_revision(Path(root.as_posix())), (revision, checksum))
            with self.assertRaisesRegex(ValueError, "source root must be exact Git checkout"):
                inventory.workspace_revision(root / "nested")
            (root / "untracked.pyc").write_bytes(b"not a tracked output")
            with self.assertRaisesRegex(ValueError, "untracked.pyc"):
                inventory.workspace_revision(root)
            (root / "untracked.pyc").unlink()
            lock.write_text("# changed lock\n")
            with self.assertRaisesRegex(ValueError, "Cargo.lock"):
                inventory.workspace_revision(root)

    def test_notice_paths_and_nonlegal_assets(self):
        for name in ("LICENSE.cbh2pgn", "LICENSE.chromium", "licenses/ChessDB-NOTICE.txt", "THIRD_PARTY_NOTICES", "AUTHORS"):
            self.assertTrue(inventory.is_notice(PurePosixPath(name)), name)
        for name in ("license.rs", "LICENSE.svg", "licenses/logo.png", "Cargo.toml"):
            self.assertFalse(inventory.is_notice(PurePosixPath(name)), name)
        self.assertTrue(inventory.primary_name(PurePosixPath("LICENSE-MIT")))
        self.assertFalse(inventory.primary_name(PurePosixPath("LICENSE.cbh2pgn")))
        self.assertFalse(inventory.primary_complete(b"MIT"))

    def archive(self, root, members):
        archive = root / "registry/cache/test/demo-1.0.0.crate"
        archive.parent.mkdir(parents=True)
        with tarfile.open(archive, "w:gz") as tar:
            for name, data in members:
                info = tarfile.TarInfo("demo-1.0.0/" + name)
                if data is None:
                    info.type = tarfile.SYMTYPE
                    info.linkname = "/outside"
                    tar.addfile(info)
                else:
                    info.size = len(data)
                    tar.addfile(info, io.BytesIO(data))
        package = {"name": "demo", "version": "1.0.0",
                   "manifest_path": str(root / "registry/src/test/demo-1.0.0/Cargo.toml"),
                   "source": inventory.REGISTRY, "license": "MIT"}
        return package, inventory.sha_file(archive)

    def test_archive_selects_actual_text_and_does_not_invent_license(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            data = b"Fake synthetic notice " * 20
            package, checksum = self.archive(root, [("LICENSE.thirdparty", data), ("license.rs", b"code")])
            found, primary, _, source = inventory.collect_archive(package, checksum, root)
            self.assertFalse(primary)
            self.assertEqual(list(found), ["LICENSE.thirdparty"])
            self.assertEqual(found["LICENSE.thirdparty"][0], data)
            self.assertTrue(source["archive_checksum_verified"])
            with self.assertRaisesRegex(ValueError, "checksum differs"):
                inventory.collect_archive(package, "0" * 64, root)

    def test_aliases_and_symlink_refused(self):
        for members in [[("LICENSE", None)], [("LICENSE", b"synthetic"), ("license", b"alias")]]:
            with tempfile.TemporaryDirectory() as name:
                root = Path(name)
                package, checksum = self.archive(root, members)
                with self.assertRaises(ValueError):
                    inventory.collect_archive(package, checksum, root)

    def test_local_notice_provenance_does_not_shadow_package_output_path(self):
        root = Path(__file__).resolve().parents[2]
        package = {"name": "plybridge-cli", "license": "GPL-3.0-or-later",
                   "manifest_path": str(root / "crates/cli/Cargo.toml")}
        found, primary, _, _ = inventory.collect_local(package, root, "a" * 40)
        self.assertTrue(primary)
        self.assertEqual(found["LICENSE"][1]["source_path"], "LICENSE")
        self.assertFalse(set(found["LICENSE"][1]) & {"path", "bytes", "sha256"})

    def test_dev_graph_exclusion_and_no_workspace_paths(self):
        ps = [{"id": pid, "name": name, "version": "0.1.0", "source": None}
              for pid, name in [("cli", "plybridge-cli"), ("gui", "plybridge-desktop"),
                                ("core", "plybridge-conversion"), ("dev", "dev-only")]]
        dep = lambda pid, kind: {"pkg": pid, "dep_kinds": [{"kind": kind}]}
        meta = {"packages": ps, "workspace_members": ["cli", "gui", "core", "dev"],
                "resolve": {"nodes": [{"id": "cli", "deps": [dep("core", "build"), dep("dev", "dev")]},
                                      {"id": "gui", "deps": [dep("core", None)]},
                                      {"id": "core", "deps": []}, {"id": "dev", "deps": []}]}}
        reached, _ = inventory.reachable_graph(meta)
        self.assertEqual(set(reached), {"cli", "gui", "core"})
        self.assertEqual(inventory.public_package_id(ps[0]), "workspace#plybridge-cli@0.1.0")

    def test_exact_debian_source_notice_requires_same_registry_archive(self):
        root = Path(__file__).resolve().parents[2]
        package = {"name": "seahash", "version": "4.1.0", "source": inventory.REGISTRY, "license": "MIT"}
        found = {}
        source = {"archive_sha256": "1c107b6f4780854c8b126e228ea8869f4d7b71260f962fefb57b996b8959ba6b",
                  "archive_checksum_verified": True}
        self.assertTrue(inventory.apply_exact_debian_source_notice(root, package, source, found, False))
        data, provenance = found["downstream/debian-copyright.txt"]
        self.assertIn(b"Files: *", data)
        self.assertTrue(provenance["not_an_upstream_package_file"])
        self.assertTrue(provenance["source_archive_byte_identical_to_registry"])
        with self.assertRaisesRegex(ValueError, "does not match"):
            inventory.apply_exact_debian_source_notice(root, package, {**source, "archive_sha256": "0" * 64}, {}, False)

    def test_objc2_historical_clarification_respects_exact_pinned_grant(self):
        root = Path(__file__).resolve().parents[2]
        grants = inventory.historical_objc2_grants(root)
        self.assertEqual(len(grants), 19)
        grant = next(x for x in grants.values() if x["name"] == "block2")
        package = {"name": grant["name"], "version": grant["version"], "license": grant["spdx"]}
        pinned = root / "scripts/preview/license-evidence/madsmtm--objc2" / grant["vcs_commit"] / "LICENSE.md"
        found = {"grant/Cargo.toml": (b"exact already verified", {}),
                 "upstream/LICENSE.md": (pinned.read_bytes(), {})}
        vcs = {"git": {"sha1": grant["vcs_commit"], "dirty": False}}
        self.assertTrue(inventory.apply_historical_objc2_grant(root, package, grant, vcs, found))
        self.assertTrue(any("LICENSE-MIT.txt" in x for x in found))
        self.assertFalse(any("LICENSE-APACHE.txt" in x or "LICENSE-ZLIB.txt" in x for x in found))
        with self.assertRaisesRegex(ValueError, "exact publisher grant"):
            inventory.apply_historical_objc2_grant(root, {**package, "license": "Apache-2.0"}, grant, vcs, found)
        with self.assertRaisesRegex(ValueError, "scope/SDK caveat"):
            inventory.apply_historical_objc2_grant(root, package, grant, vcs, {"grant/Cargo.toml": (b"exact", {})})

    def test_canonical_grants_select_only_explicit_apache_option(self):
        root = Path(__file__).resolve().parents[2]
        grants = inventory.canonical_grants(root)
        self.assertEqual({key[0] for key in grants}, {"mac", "pathfinder_geometry"})
        for grant in grants.values():
            self.assertEqual(grant["chosen_license"], "Apache-2.0")
            path = root / "scripts/preview/license-evidence" / grant["canonical_path"]
            self.assertEqual(inventory.sha_file(path), grant["canonical_sha256"])
            with self.assertRaisesRegex(ValueError, "does not match package"):
                inventory.apply_canonical_grant(root, {"license": "MIT"}, grant, {})


if __name__ == "__main__":
    unittest.main()
