"""Real X11 keyboard/dialog and native conversion tests; disposable fixture data only."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

spec = importlib.util.spec_from_file_location("lab_atspi", "scripts/linux/atspi-smoke.py")
at = importlib.util.module_from_spec(spec)
spec.loader.exec_module(at)
desktop, cli, out = (Path(p).resolve() for p in sys.argv[1:])
fixture = Path("crates/conversion/tests/fixtures/annotated.pgn").resolve()
out.mkdir(parents=True, exist_ok=True)
report = {"status": "failed", "checks": {}, "environment": "Disposable X11 / AT-SPI / OS file chooser; no simulated dialog"}
checks = report["checks"]
proc = None


def wait(fn, description, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = fn()
        if value:
            return value
        time.sleep(.15)
    raise AssertionError(description)


def xdo(*args):
    return subprocess.check_output(["xdotool", *map(str, args)], text=True).strip()


def windows(title):
    p = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", title], capture_output=True, text=True)
    return p.stdout.split()


def nodes():
    return at.tree(app)[0]


def has(text):
    return any(text in (n["name"] or "") or text in (n["text"] or "") for n in nodes())


def focused():
    return [n["name"] for n in nodes() if n["focused"]]


def enabled_button(name):
    return any(n["name"] == name and n["role"] == "push button" and n["enabled"] and n["sensitive"] for n in nodes())


def disabled_button(name):
    return any(n["name"] == name and n["role"] == "push button" and not (n["enabled"] and n["sensitive"]) for n in nodes())


def selected_format(name):
    # AccessKit exposes explicit toggle state via AT-SPI, independent of visual
    # styling. Require the exact selected destination control, not substrings.
    return any(n["name"] == name and (n["checked"] or n["pressed"] or n["selected"]) for n in nodes())


def key(*keys):
    xdo("key", "--clearmodifiers", *keys)


def navigate(name):
    for _ in range(30):
        if name in focused():
            return
        key("Tab")
        time.sleep(.15)
    raise AssertionError(f"Tab did not reach {name}; focused={focused()}")


def press(name):
    navigate(name)
    key("Return")


def dialog(title, path=None):
    # RFD's Linux portal has the requested title; its real Zenity fallback
    # currently does not forward the title. Identify a newly visible native
    # chooser rather than assuming the fallback uses the requested name.
    def chooser():
        candidates = []
        for win in windows(".*"):
            if win in baseline_windows or win == main_window:
                continue
            try:
                geometry = dict(line.split("=", 1) for line in xdo("getwindowgeometry", "--shell", win).splitlines() if "=" in line)
                width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])
                name = xdo("getwindowname", win)
                # GTK may expose a tiny named utility window before the real
                # chooser. Select the new large mapped window, not that helper.
                if width >= 250 and height >= 180:
                    candidates.append((width * height, win, name))
            except (subprocess.CalledProcessError, KeyError, ValueError):
                continue
        return max(candidates)[1] if candidates else None
    win = wait(chooser, f"No real {title} dialog")
    checks.setdefault("dialog_windows", []).append({"operation": title, "window_title": xdo("getwindowname", win)})
    xdo("windowfocus", "--sync", win)
    time.sleep(.7)
    if path is None:
        key("Escape")
    else:
        key("ctrl+l")
        time.sleep(.3)
        key("ctrl+a")
        xdo("type", "--clearmodifiers", "--", str(path))
        time.sleep(.3)
        key("Return")
        time.sleep(.8)
        if win in windows(".*"):
            key("Return")
    try:
        wait(lambda: win not in windows(".*"), f"{title} dialog did not close")
    except AssertionError:
        subprocess.run(["import", "-window", win, str(out / "native-dialog-failure.png")], check=False)
        checks["visible_windows_at_failure"] = [{"id": w, "name": xdo("getwindowname", w)} for w in windows(".*")]
        raise
    xdo("windowfocus", "--sync", main_window)
    time.sleep(.3)


def screenshot(name):
    # AT-SPI can expose the new tree before the compositor paints. Retain only
    # a real, nonblank rendered frame and fail explicitly if none arrives.
    path = out / name
    for _ in range(12):
        subprocess.run(["import", "-window", main_window, str(path)], check=True)
        variance = float(subprocess.check_output([
            "identify", "-format", "%[fx:standard_deviation]", str(path)
        ], text=True))
        if variance > 0.005:
            return
        time.sleep(.25)
    raise AssertionError(f"No nonblank rendered screenshot: {name}")


def verify(a, b):
    result = json.loads(subprocess.check_output([str(cli), "--json", "verify", str(a), str(b)], text=True))
    assert result["equal"], result
    return result


try:
    at.activate_test_bus()
    at.Atspi.init()
    with tempfile.TemporaryDirectory(prefix="plybridge-desktop-m1-") as tmp, (out / "desktop-extended.log").open("w") as log:
        directory = Path(tmp)
        source = directory / "source.pgn"
        native = directory / "converted.pbyte"
        exported = directory / "exported.pgn"
        receipt = directory / "receipt.json"
        shutil.copyfile(fixture, source)
        before = hashlib.sha256(source.read_bytes()).hexdigest()
        proc = subprocess.Popen([str(desktop)], cwd=directory, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        app = wait(lambda: at.app_for_pid(proc.pid), "No accessible GPUI application", 35)
        main_window = wait(lambda: windows("^PlyBridge.*Convert$"), "No GPUI window")[0]
        xdo("windowsize", main_window, 1160, 820)
        xdo("windowfocus", "--sync", main_window)
        wait(lambda: has("Open source…") and has("Convert chess databases") and has("Files stay on your device."), "Initial source-first workspace missing")
        assert not has("Choose destination…") and not has("Start conversion") and not has("Source game preview"), "Inactive conversion controls in welcome state"
        checks["empty_source_first"] = True
        screenshot("desktop-welcome.png")
        baseline_windows = set(windows(".*"))
        # A real open dialog is cancelled, then reopened using keyboard traversal.
        press("Open source…")
        dialog("Open source")
        wait(lambda: "Open source…" in focused(), "Focus not restored after cancelling source dialog")
        checks["cancel_open_focus"] = True
        press("Open source…")
        dialog("Open source", source)
        wait(lambda: has("Alice Example"), "Real source preview missing")
        wait(lambda: "Open source…" in focused(), "Focus not restored after inspection")
        checks["source_dialog_focus"] = True
        wait(lambda: has("Choose destination…") and selected_format("PlyByte") and has("Fidelity: Strict"), "Inspected route missing")
        wait(lambda: has("White wins, 1–0") and has("Draw, ½–½") and has("Result missing"), "Accessible score labels missing")
        assert not has("Value(WhiteWin)") and not has("Value(Draw)"), "Internal score representation leaked into preview"
        checks["accessible_preview_results"] = True
        assert not has("Fidelity and format capabilities"), "Technical details open by default"
        screenshot("desktop-inspected.png")
        press("Show technical details")
        wait(lambda: has("Fidelity and format capabilities"), "Full format capabilities inaccessible")
        press("Hide technical details")
        wait(lambda: not has("Fidelity and format capabilities"), "Technical details not collapsed")
        checks["technical_disclosure"] = True
        press("Choose destination…")
        dialog("Choose destination", native)
        wait(lambda: has("Ready to convert."), "Destination preflight missing")
        wait(lambda: "Choose destination…" in focused(), "Destination focus not restored")
        checks["destination_dialog_focus"] = True
        wait(lambda: enabled_button("Start conversion"), "Admitted destination action not enabled")
        press("Start conversion")
        wait(lambda: has("Completed: 3 records; verification passed; 0 lost fields."), "Keyboard conversion did not complete")
        wait(lambda: disabled_button("Start conversion"), "Completed destination action remains enabled")
        checks["destination_action_state"] = True
        checks["keyboard_import"] = verify(source, native)
        press("Export receipt")
        dialog("Export receipt", receipt)
        wait(lambda: has("Receipt exported."), "Receipt export did not finish")
        wait(lambda: "Export receipt" in focused(), "Receipt focus not restored")
        saved = json.loads(receipt.read_text())
        assert saved["outcome"] == "completed" and saved["verification"]["equal"]
        checks["receipt_dialog_focus"] = True
        screenshot("desktop-receipt.png")
        # Reopen the real native output and export from the very same desktop session.
        press("Open source…")
        dialog("Open source", native)
        wait(lambda: has("PlyByte · 3 records") and has("Alice Example") and selected_format("PGN"), "Friendly native preview missing")
        wait(lambda: has("Allow PGN format differences") and has("PGN cannot retain internal database IDs."), "Plain explicit PGN fidelity consent missing")
        press("Show technical details")
        wait(lambda: has("Source: plybyte-native 0.4.0"), "Exact native driver identity missing from technical disclosure")
        press("Hide technical details")
        checks["native_friendly_and_technical_identity"] = True
        press("Choose destination…")
        dialog("Choose destination", exported)
        wait(lambda: has("Ready to convert."), "Export preflight missing")
        press("Start conversion")
        wait(lambda: has("Completed: 3 records; verification passed; 0 lost fields."), "Reverse GUI conversion failed")
        checks["keyboard_export"] = verify(source, exported)
        assert hashlib.sha256(source.read_bytes()).hexdigest() == before
        checks["source_unchanged"] = True
        screenshot("desktop-reverse.png")
        # Select the fresh SCID folder destination in the same real workspace.
        si4_source = directory / "si4-source.pgn"
        si4 = directory / "converted.scid4"
        si4_source.write_text('[Event "SCID family fixture"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 $1 {Center} (1. d4 d5) e5 1-0\n', encoding="utf-8")
        press("Open source…")
        dialog("Open source", si4_source)
        wait(lambda: has("SCID family fixture"), "SCID source preview missing")
        press("SCID folder")
        wait(lambda: selected_format("SCID folder"), "SCID destination format missing")
        press("Choose destination…")
        dialog("Choose a new SCID database folder name", si4)
        wait(lambda: has("Ready to convert."), "SCID destination preflight missing")
        press("Start conversion")
        wait(lambda: has("Completed: 1 records; verification passed; 0 lost fields."), "SCID GUI conversion did not complete")
        assert {p.name for p in si4.iterdir()} == {"database.si4", "database.sg4", "database.sn4"}
        checks["keyboard_scid4_folder"] = verify(si4_source, si4)
        screenshot("desktop-scid4.png")
        press("Benchmark queries")
        wait(lambda: has("Query benchmark complete: 6 of 6 workloads verified"), "Representative query benchmark failed", 45)
        wait(lambda: has("Representative query benchmark"), "Query-only results panel missing")
        checks["keyboard_query_benchmark"] = True
        screenshot("desktop-query-benchmark.png")
        # Actual bundled standalone MIT helper, selected from the app's
        # trusted test installation beside the desktop executable.
        assert (desktop.parent / "brett-format-driver").is_file()
        press("More drivers…")
        press("Brett: write fresh CBH…")
        brett = directory / "verified-cbh-folder"
        dialog("Choose new verified Brett output folder name", brett)
        wait(lambda: has("Brett writer Completed; exact portable verification passed."), "Brett GUI writer did not complete", 45)
        result = json.loads(subprocess.check_output([str(cli), "--json", "verify-brett-write", str(si4_source), str(brett), "--destination-format", "cbh"], text=True))
        assert result["logical"]["equal"] and result["logical"]["source_records"] == 1
        checks["keyboard_brett_writer"] = True
        screenshot("desktop-brett-writer.png")
        press("Hide more drivers")
        # Select the bundled independent helper for a truly comparable
        # comment-free export workflow. No native chooser should be needed.
        bench_source = directory / "benchmark-source.pgn"
        bench_source.write_text('[Event "Brett benchmark fixture"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 e5 1-0\n', encoding="utf-8")
        press("Open source…")
        dialog("Open source", bench_source)
        wait(lambda: has("Brett benchmark fixture"), "Independent export source preview missing")
        press("More drivers…")
        press("Compare Brett export…")
        wait(lambda: has("Benchmark completed: 1 records; 2 measured driver lanes."), "Bundled Brett benchmark did not complete without a chooser", 45)
        # Both separate lane measurement labels must be present to assistive
        # technology, even if their text is identical. GPUI debug aborts on
        # duplicate accessibility IDs; optimized builds can silently omit one.
        wait(lambda: has("Brett independent format helper (caller-selected)") and sum(1 for n in nodes() if (n["name"] or "").startswith("Verified · ")) == 2, "Independent export lanes not both verified and accessible")
        assert not has("Not equivalent / failed") and not has("Not ranked")
        checks["keyboard_bundled_brett_benchmark"] = True
        screenshot("desktop-brett-benchmark.png")
        press("Hide more drivers")
        # Application theme only, no system preference changes.
        if has("Dark appearance"):
            press("Dark appearance")
        wait(lambda: has("Light appearance"), "Dark appearance state missing")
        screenshot("desktop-dark.png")
        checks["dark_appearance"] = True
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), f"No {percent}% text state")
        screenshot("desktop-dark-200.png")
        # Verify named route controls remain keyboard reachable when cards
        # stack at enlarged text; a screenshot alone is not accessibility proof.
        navigate("Open source…")
        assert "Open source…" in focused()
        navigate("Choose destination…")
        assert "Choose destination…" in focused()
        screenshot("desktop-dark-200-destination-focus.png")
        navigate("Show technical details")
        assert "Show technical details" in focused()
        screenshot("desktop-dark-200-technical-focus.png")
        checks["text_200"] = True
        for percent in (175, 150, 125, 100):
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), f"No {percent}% text state")
        press("Light appearance")
        wait(lambda: has("Dark appearance"), "Light appearance state missing")
        xdo("windowsize", main_window, 760, 820)
        navigate("Open source…")
        screenshot("desktop-narrow.png")
        navigate("Choose destination…")
        assert "Choose destination…" in focused()
        xdo("windowsize", main_window, 1160, 820)
        checks["narrow_route_focus"] = True
        # Cancellation of actual native conversion; fixture is intentionally large enough to observe progress.
        long_source = directory / "cancel-source.pgn"
        cancelled = directory / "cancelled.pbyte"
        # The optimized durable batch completes small inputs much faster. Use a
        # bounded richer 100k fixture so the actual keyboard has time to cancel
        # a real in-flight operation, not a synthetic delayed callback.
        long_source.write_text('[Event "Cancellation fixture"]\n[Result "*"]\n\n1. e4 {Center} (1. d4 d5 2. c4) e5 2. Nf3 Nc6 *\n\n' * 100000)
        long_hash = hashlib.sha256(long_source.read_bytes()).hexdigest()
        press("Open source…")
        dialog("Open source", long_source)
        wait(lambda: has("Cancellation fixture"), "Long source preview missing")
        press("Choose destination…")
        dialog("Choose destination", cancelled)
        wait(lambda: has("Ready to convert."), "Cancellation destination preflight missing")
        press("Start conversion")
        wait(lambda: has("Cancel operation"), "No Cancel button during conversion")
        press("Cancel operation")
        wait(lambda: has("Cancelled:"), "No cancelled terminal outcome", 30)
        assert not cancelled.exists()
        assert not list(directory.glob(".plybridge-stage-*"))
        assert hashlib.sha256(long_source.read_bytes()).hexdigest() == long_hash
        checks["gui_cancel"] = True
        screenshot("desktop-cancelled.png")
        report["status"] = "passed"
except Exception as exc:
    report["error"] = str(exc)
    if proc and proc.poll() is None:
        try:
            report["accessible_nodes_at_failure"] = [{"role": n["role"], "name": n["name"], "text": n["text"], "enabled": n["enabled"], "sensitive": n["sensitive"], "checked": n["checked"], "pressed": n["pressed"], "selected": n["selected"]} for n in nodes()]
        except Exception:
            pass
    if proc and proc.poll() is None:
        try:
            screenshot("desktop-extended-failure.png")
        except Exception:
            pass
finally:
    if proc and proc.poll() is None:
        os.killpg(proc.pid, signal.SIGTERM)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
    (out / "desktop-extended.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
sys.exit(0 if report["status"] == "passed" else 1)
