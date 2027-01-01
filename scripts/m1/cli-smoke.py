"""Native CLI fixture smoke; no private files and no synthetic production path."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

binary, out = map(Path, sys.argv[1:])
binary = binary.resolve()
out.mkdir(parents=True, exist_ok=True)
fixture = Path("crates/conversion/tests/fixtures/annotated.pgn").resolve()
def run(*args):
    p = subprocess.run([str(binary), "--json", *map(str, args)], capture_output=True, text=True)
    if p.returncode:
        raise RuntimeError(f"{args[0]} failed ({p.returncode}): {p.stdout}\n{p.stderr}")
    return json.loads(p.stdout)
with tempfile.TemporaryDirectory() as temp:
    directory = Path(temp)
    db = directory / "fixture.pbyte"
    pgn = directory / "export.pgn"
    report = {"inspection": run("inspect", fixture), "import": run("convert", fixture, db),
              "native_inspection": run("inspect", db), "export": run("convert", db, pgn),
              "verify": run("verify", fixture, pgn)}
    assert report["import"]["outcome"] == report["export"]["outcome"] == "completed"
    assert report["verify"]["equal"] and report["verify"]["source_records"] == 3
    assert report["native_inspection"]["record_count"] == 3
    for key in ("import", "export"):
        # No ephemeral machine paths needed in public fixture evidence.
        report[key]["plan"]["source"] = Path(report[key]["plan"]["source"]).name
        report[key]["plan"]["destination"] = Path(report[key]["plan"]["destination"]).name
    (out / "cli-roundtrip.json").write_text(json.dumps(report, indent=2) + "\n")

# Real public synthetic native source routes, through the exact application CLI.
native_root = Path("crates/conversion/tests/fixtures/native").resolve()
with tempfile.TemporaryDirectory() as temp:
    directory = Path(temp)
    native_reports = []
    for rel, count in (
        ("classic/synthetic-classic.cbh", 1),
        ("modern/synthetic-modern.2cbh", 1),
        ("synthetic.cbv", 1),
        ("scid5/geometry.si5", 112),
    ):
        source = native_root / rel
        destination = directory / (source.stem + "-" + source.suffix[1:] + ".pbyte")
        preview = run("inspect", source)
        result = run("convert", source, destination, "--allow-native-projection")
        verification = run("verify", source, destination, "--allow-native-projection")
        benchmark_receipt = directory / f"native-read-{count}-{source.suffix[1:]}.json"
        comparison = run("benchmark", source, "--runs", 1, "--receipt", benchmark_receipt)
        assert json.loads(benchmark_receipt.read_text()) == comparison
        saved = benchmark_receipt.read_bytes()
        denied = subprocess.run([str(binary), "--json", "benchmark", str(source), "--runs", "1",
                                 "--receipt", str(benchmark_receipt)], capture_output=True, text=True)
        assert denied.returncode != 0 and benchmark_receipt.read_bytes() == saved
        assert result["outcome"] == "completed" and result["written_records"] == count
        assert verification["equal"] and verification["source_records"] == count
        assert comparison["reference_records"] == count
        assert comparison["lanes"][0]["status"] in ("valid", "scoped")
        assert comparison["lanes"][0]["trials"][0]["digest"] == comparison["reference_digest"]
        result["plan"]["source"] = Path(result["plan"]["source"]).name
        result["plan"]["destination"] = Path(result["plan"]["destination"]).name
        native_reports.append({"fixture":rel, "preview":preview, "convert":result,
                               "verify":verification, "benchmark":comparison})
    # Strict native ChessBase input cannot silently drop source metadata.
    denied = subprocess.run([str(binary), "--json", "convert",
                             str(native_root / "classic/synthetic-classic.cbh"),
                             str(directory / "must-not-exist.pbyte")],
                            capture_output=True,text=True)
    assert denied.returncode != 0 and not (directory / "must-not-exist.pbyte").exists()
    native_reports.append({"strict_chessbase_projection_refused":True})
    (out / "cli-native-formats.json").write_text(json.dumps(native_reports,indent=2)+"\n")


# Publish the complete three-file family, then verify via folder and index.
with tempfile.TemporaryDirectory() as temp:
    directory = Path(temp)
    source = directory / "portable.pgn"
    source.write_text('[Event "Synthetic SI4 smoke"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 $1 {Center} (1. d4 d5) e5 1-0\n', encoding="utf-8")
    original = source.read_bytes()
    dest = directory / "published.scid4"
    result = run("convert", source, dest)
    assert result["outcome"] == "completed" and result["written_records"] == 1
    assert {p.name for p in dest.iterdir()} == {"database.si4", "database.sg4", "database.sn4"}
    by_folder = run("verify", source, dest)
    by_index = run("verify", source, dest / "database.si4")
    assert by_folder["equal"] and by_index["equal"]
    assert source.read_bytes() == original
    denied = subprocess.run([str(binary), "--json", "convert", str(source), str(dest)], capture_output=True, text=True)
    assert denied.returncode != 0 and run("verify", source, dest)["equal"]
    result["plan"]["source"] = source.name
    result["plan"]["destination"] = dest.name
    (out / "cli-scid4-family.json").write_text(json.dumps({"conversion": result, "verify_folder": by_folder, "verify_index": by_index, "existing_refused": True}, indent=2) + "\n")
    query_receipt = directory / "query-report.json"
    query = run("query-benchmark", dest / "database.si4", "--runs", 1, "--receipt", query_receipt)
    assert json.loads(query_receipt.read_text()) == query
    saved = query_receipt.read_bytes()
    denied = subprocess.run([str(binary), "--json", "query-benchmark", str(dest / "database.si4"),
                             "--runs", "1", "--receipt", str(query_receipt)], capture_output=True, text=True)
    assert denied.returncode != 0 and query_receipt.read_bytes() == saved
    assert len(query["cases"]) == 6
    assert all(c["full_membership_verified"] for c in query["cases"]), query
    (out / "cli-query-benchmark.json").write_text(json.dumps(query, indent=2) + "\n")

# Actual separately compiled MIT helper path. No simulated driver output.
if helper := os.environ.get("PLYBRIDGE_TEST_BRETT"):
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        source = directory / "strict.pgn"
        source.write_text('[Event "Synthetic Brett writer"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 e5 (1... c5 2. Nf3) 2. Nf3 Nc6 1-0\n', encoding="utf-8")
        before = source.read_bytes()
        reports = []
        for format in ("cbh", "two-cbh", "si4"):
            dest = directory / (format + "-folder")
            receipt = run("brett-write", source, dest, "--destination-format", format, "--brett-writer", helper)
            verification = run("verify-brett-write", source, dest, "--destination-format", format)
            assert receipt["outcome"] == "completed" and verification["logical"]["equal"], receipt
            assert source.read_bytes() == before
            assert receipt["verification"]["target_coverage"]["games"] == 1
            receipt["plan"]["source"] = source.name
            receipt["plan"]["destination"] = dest.name
            receipt["plan"]["helper"] = Path(helper).name
            reports.append({"format": format, "receipt":receipt, "verification":verification})
        (out / "cli-brett-write.json").write_text(json.dumps(reports, indent=2) + "\n")

# Actual CLI writer-comparison receipt path also exports a failed independent
# lane. An owned synthetic nonwriter is intentionally invalid, not a claimed
# competitor; the native lane still executes and is independently verified.
if os.name == "posix":
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        source = directory / "writer-source.pgn"
        source.write_text('[Event "Synthetic invalid writer receipt"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 e5 1-0\n', encoding="utf-8")
        before = source.read_bytes()
        fake = directory / "invalid-writer"
        fake.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        fake.chmod(0o700)
        receipt = directory / "writer-report.json"
        args = [str(binary), "--json", "benchmark-write", str(source),
                "--scid-writer-reference", str(fake), "--runs", "1", "--receipt", str(receipt)]
        result = subprocess.run(args, capture_output=True, text=True)
        assert result.returncode == 2, (result.stdout, result.stderr)
        report = json.loads(result.stdout)
        assert json.loads(receipt.read_text()) == report
        assert report["lanes"][0]["status"] == "valid"
        assert report["lanes"][1]["status"] == "invalid"
        assert report["lanes"][1]["median_seconds"] is None
        saved = receipt.read_bytes()
        denied = subprocess.run(args, capture_output=True, text=True)
        assert denied.returncode != 0 and receipt.read_bytes() == saved
        assert source.read_bytes() == before
