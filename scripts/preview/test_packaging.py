"""Synthetic packaging tests; no project source disclosure or executable launch."""
import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest
import tarfile
import zipfile

HERE = Path(__file__).parent


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, HERE / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


pack = load("test_pack", "package-preview.py")
verify = load("test_verify", "verify-preview.py")


class TestPreviewPackaging(unittest.TestCase):
    def test_safe_paths(self):
        for bad in ("../escape", "/absolute", "C:/escape", "PlyBridge-preview/../../escape", "PlyBridge-preview\\escape", "unrelated/a"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify.safe_member(bad)
        for bad in ("/absolute", "C:/escape", "../outside", "foo\\bar", "\nname"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify.safe_relative(bad)
        verify.safe_member("PlyBridge-preview/PlyBridge.app/Contents/MacOS/PlyBridge")
        verify.safe_relative("licenses/application-dependencies/example/LICENSE")

    def test_ordered_deterministic_archives_and_manifest(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            stage = root / "PlyBridge-preview"
            stage.mkdir()
            (stage / "z.txt").write_text("synthetic fixture")
            (stage / "a.txt").write_text("synthetic fixture two")
            manifest = pack.file_manifest(stage)
            self.assertEqual([x["name"] for x in manifest], ["a.txt", "z.txt"])
            for system, suff in (("windows", "zip"), ("linux", "tar.gz")):
                a, b = root / f"a.{suff}", root / f"b.{suff}"
                pack.create_archive(stage, a, system)
                pack.create_archive(stage, b, system)
                self.assertEqual(pack.digest(a), pack.digest(b))
                if system == "windows":
                    with zipfile.ZipFile(a) as z:
                        self.assertEqual(z.namelist(), ["PlyBridge-preview/a.txt", "PlyBridge-preview/z.txt"])
                else:
                    with tarfile.open(a) as tar:
                        self.assertIn("PlyBridge-preview/a.txt", tar.getnames())
            with self.assertRaises(FileExistsError):
                pack.create_archive(stage, root / "a.zip", "windows")
            self.assertEqual(pack.digest(stage / "a.txt"), manifest[0]["sha256"])

    def test_invalid_architecture_and_windows_subsystem(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            pe = bytearray(256)
            pe[:2] = b"MZ"
            struct.pack_into("<I", pe, 60, 64)
            pe[64:68] = b"PE\0\0"
            struct.pack_into("<H", pe, 68, 0x8664)
            struct.pack_into("<H", pe, 64 + 24, 0x20B)
            struct.pack_into("<H", pe, 64 + 24 + 68, 2)
            exe = root / "example.exe"
            exe.write_bytes(pe)
            self.assertEqual(pack.architecture(exe, "x86_64-pc-windows-msvc"), str(0x8664))
            self.assertEqual(pack.windows_subsystem(exe), 2)
            with self.assertRaises(ValueError):
                pack.architecture(exe, "aarch64-pc-windows-msvc")
            struct.pack_into("<H", pe, 64 + 24 + 68, 3)
            exe.write_bytes(pe)
            self.assertEqual(pack.windows_subsystem(exe), 3)

    def test_license_inventory_requires_exact_claimed_files(self):
        import hashlib, json
        with tempfile.TemporaryDirectory() as d:
            root = Path(d); inv = root / "inventory"; inv.mkdir()
            notice = inv / "notices" / "demo" / "LICENSE"
            notice.parent.mkdir(parents=True)
            notice.write_text("FAKE TEST ONLY, not a distribution license")
            sha = pack.digest(notice)
            lock = pack.digest(pack.ROOT / "Cargo.lock")
            commit = "test-commit"
            target = "x86_64-unknown-linux-gnu"
            source = {"target": target, "source_git_commit": commit, "cargo_lock_sha256": lock, "sources": [{"id": "demo", "kind": "registry", "archive_checksum_verified": True}]}
            (inv / "source-manifest.json").write_text(json.dumps(source))
            receipt = {"schema_version": 1, "target": target, "source_git_commit": commit, "cargo_lock_sha256": lock, "package_count": 1, "notice_count": 1, "source_manifest_sha256": pack.digest(inv / "source-manifest.json"), "packages": [{"id": "demo", "files": [{"path": "notices/demo/LICENSE", "sha256": sha, "bytes": notice.stat().st_size}]}]}
            (inv / "packages.json").write_text(json.dumps(receipt))
            pack.copy_inventory(inv, root / "copy", target=target, commit=commit, helper=False)
            self.assertEqual(pack.digest(root / "copy" / "notices" / "demo" / "LICENSE"), sha)
            (inv / "unclaimed.txt").write_text("not a notice")
            with self.assertRaises(ValueError):
                pack.copy_inventory(inv, root / "wrong", target=target, commit=commit, helper=False)
            (inv / "unclaimed.txt").unlink()
            notice.write_text("changed fake test text")
            with self.assertRaises(ValueError):
                pack.copy_inventory(inv, root / "changed", target=target, commit=commit, helper=False)
            with self.assertRaises(ValueError):
                pack.copy_inventory(inv, root / "other", target=target, commit="wrong", helper=False)

if __name__ == "__main__":
    unittest.main()
