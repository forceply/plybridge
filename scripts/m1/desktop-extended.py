"""Real X11 keyboard/dialog and native conversion tests; disposable fixture data only."""
import hashlib
import importlib.util
import json
import os
import re
from collections import Counter
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from PIL import Image

spec = importlib.util.spec_from_file_location("lab_atspi", "scripts/linux/atspi-smoke.py")
at = importlib.util.module_from_spec(spec)
spec.loader.exec_module(at)
desktop, cli, out = (Path(p).resolve() for p in sys.argv[1:])
fixture = Path("crates/conversion/tests/fixtures/annotated.pgn").resolve()
out.mkdir(parents=True, exist_ok=True)
report = {"status": "failed", "checks": {}, "environment": "Disposable X11 / AT-SPI / OS file chooser; no simulated dialog"}
checks = report["checks"]
proc = None
focus_geometry_minheight = None


def wait(fn, description, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if proc is not None and proc.poll() is not None:
            raise AssertionError(f"Desktop exited ({proc.returncode}) while waiting: {description}; see desktop-extended.log")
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


def focused_control_rect(name=None):
    data, accessibles = at.tree(app)
    for item, node in zip(data, accessibles):
        role = item["role"].lower()
        if not item["focused"] or not ("button" in role or role in ("table", "table cell", "column header", "row header")):
            continue
        if name is not None and item["name"] != name:
            continue
        component = node.get_component_iface()
        if not component:
            raise AssertionError(f"Focused {item['name']} lacks AT-SPI component geometry")
        # AccessKit's WINDOW coordinates are relative to the client origin.
        # This is actual laid-out geometry, not the semantic Showing flag.
        rect = component.get_extents(at.Atspi.CoordType.WINDOW)
        return {"name": item["name"], "role": role, "x": rect.x, "y": rect.y,
                "width": rect.width, "height": rect.height}
    return None


def window_size():
    geometry = dict(line.split("=", 1) for line in
                    xdo("getwindowgeometry", "--shell", main_window).splitlines() if "=" in line)
    return int(geometry["WIDTH"]), int(geometry["HEIGHT"])


def in_viewport(rect, width, height, min_height):
    # A partial intersection (or a clipped/zero-size accessible node) is not
    # a pass. Allow only the two-pixel rounding tolerance of the X11 client.
    if rect is None:
        return False
    minimum = min_height if "button" in rect["role"] else 16
    return (rect["width"] >= minimum and rect["height"] >= minimum
            and rect["x"] >= -2 and rect["y"] >= -2
            and rect["x"] + rect["width"] <= width + 2
            and rect["y"] + rect["height"] <= height + 2)


def assert_focus_visible(name, min_height):
    width, height = window_size()
    deadline = time.monotonic() + 4
    last = None
    while time.monotonic() < deadline:
        last = focused_control_rect(name)
        if in_viewport(last, width, height, min_height):
            checks.setdefault("focus_geometry", []).append(
                {**last, "window_width": width, "window_height": height, "minimum_height": min_height})
            return
        time.sleep(.1)
    raise AssertionError(f"Focused control not fully visible: {name}, rect={last}, viewport={width}×{height}")


def assert_button_visible(name, min_height):
    width, height = window_size()
    def visible():
        data, accessible = at.tree(app)
        for item, node in zip(data, accessible):
            if item["role"] != "push button" or item["name"] != name:
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            r = component.get_extents(at.Atspi.CoordType.WINDOW)
            rect = {"name": name, "role": "push button", "x": r.x, "y": r.y,
                    "width": r.width, "height": r.height}
            if in_viewport(rect, width, height, min_height):
                return rect
        return None
    measured = wait(visible, f"Primary action {name} not visible", 5)
    checks.setdefault("query_receipt_action_geometry", []).append({**measured, "window": [width, height]})
    return measured


def assert_query_header_visible(scale):
    width, height = window_size()
    def visible_heading():
        data, accessible = at.tree(app)
        matches = []
        for item, node in zip(data, accessible):
            if item["role"] != "label" or item["name"] != "Query benchmark":
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            r = component.get_extents(at.Atspi.CoordType.WINDOW)
            rect = {"name": item["name"], "role": item["role"], "x": r.x, "y": r.y,
                    "width": r.width, "height": r.height}
            if in_viewport(rect, width, height, 16):
                matches.append(rect)
        return matches[0] if len(matches) == 1 else None
    heading = wait(visible_heading, "Query heading does not fit the actual viewport", 5)
    back = assert_button_visible("Back to conversion", int(44 * scale / 100))
    save = assert_button_visible("Save query benchmark receipt…", int(44 * scale / 100))
    assert back["width"] < width / 2, "Back action still spans the workspace"
    assert not has("Representative query benchmark"), "Long clipped heading regressed"
    checks.setdefault("query_header_fit", []).append({
        "scale": scale, "window": [width, height], "heading": heading, "back": back, "save": save,
    })


def assert_preview_focus(ordinal=None, scale=100):
    # GPUI intentionally exposes the selected row as the accessibility
    # active descendant while the underlying table FocusHandle stays focused.
    # Accept that exact focused, selected descendant (not selection alone or
    # arbitrary focus), and independently require the viewport/table geometry.
    width, height = window_size()
    def rect(item, node):
        component = node.get_component_iface()
        if component is None:
            return None
        r = component.get_extents(at.Atspi.CoordType.WINDOW)
        return {"name": item["name"], "role": item["role"],
                "x": r.x, "y": r.y, "width": r.width, "height": r.height}
    def under_preview(node):
        for _ in range(12):
            node = node.get_parent()
            if node is None:
                return False
            if node.get_role_name() == "table" and node.get_name() == "Source game preview":
                return True
        return False
    def observed():
        data, accessible = at.tree(app)
        tables = [(item, node) for item, node in zip(data, accessible)
                  if item["role"] == "table" and item["name"] == "Source game preview"]
        if len(tables) != 1:
            return None
        table, table_node = tables[0]
        table_rect = rect(table, table_node)
        if not in_viewport(table_rect, width, height, 16):
            return None
        selected = [(item, node) for item, node in zip(data, accessible)
                    if item["role"] == "table row" and item["selected"] and under_preview(node)]
        if ordinal is None:
            if not table["focused"] or selected:
                return None
            focused_name = table["name"]
            row_rect = None
        else:
            if len(selected) != 1:
                return None
            row, row_node = selected[0]
            # Both adaptive table representations must preserve exact names
            # and the separately visible result (not just an offscreen AX label).
            if (not row["name"].startswith(f"{ordinal}, ")
                or f"Synthetic White {ordinal:02}" not in row["name"]
                or f"Synthetic Black {ordinal:02}" not in row["name"]):
                return None
            # The actual selected row can be the focused AX active descendant
            # even though it is not a separate keyboard focus stop.
            if not row["focused"]:
                return None
            focused_name = row["name"]
            row_rect = rect(row, row_node)
            if (not row_rect or row_rect["height"] < int(scale * .38) - 4
                or row_rect["y"] < table_rect["y"] - 2
                or row_rect["y"] + row_rect["height"] > table_rect["y"] + table_rect["height"] + 2
                or row_rect["x"] < table_rect["x"] - 2
                or row_rect["x"] + row_rect["width"] > table_rect["x"] + table_rect["width"] + 2):
                return None
            score = ("White wins, 1–0", "Black wins, 0–1", "Draw, ½–½")[(ordinal-1) % 3]
            result_rects = []
            for item, node in zip(data, accessible):
                if item["role"] != "table cell" or item["name"] != score or not under_preview(node):
                    continue
                cell = rect(item, node)
                if (in_viewport(cell, width, height, 16)
                    and cell["x"] >= table_rect["x"] - 2
                    and cell["x"] + cell["width"] <= table_rect["x"] + table_rect["width"] + 2
                    and cell["y"] >= row_rect["y"] - 2
                    and cell["y"] + cell["height"] <= row_rect["y"] + row_rect["height"] + 2):
                    result_rects.append(cell)
            if len(result_rects) != 1:
                return None
            row_rect["visible_result"] = result_rects[0]
        return {"ordinal": ordinal, "scale": scale, "window": [width, height],
                "focused_accessible": focused_name, "table": table_rect, "row": row_rect}
    evidence = wait(observed, f"Preview focus/selected row geometry failed for row {ordinal} at {scale}%", 5)
    checks.setdefault("preview_selection_focus_geometry", []).append(evidence)


def assert_selected_event(source_name, event, score, plies, white, black):
    # Compact presentation puts the Event and plies in the selected-record
    # detail. Verify actual native row selection rather than expecting the old
    # hidden Event column, and exercise clearing it before the next action.
    wait(lambda: has(source_name) and has("Source game preview"),
         f"Actual source preview missing: {source_name}")
    navigate("Source game preview")
    key("Escape")
    wait(lambda: "Source game preview" in focused(),
         "Preview selection did not clear before checking actual event")
    key("Down")
    wait(lambda: any(n["role"] == "label" and n["name"] == event for n in nodes())
         and has(f"{white} — {black}") and has(f"{score} · {plies} plies"),
         f"Selected record metadata missing for {source_name}")
    selected = [n for n in nodes() if n["role"] == "table row" and n["selected"]]
    assert len(selected) == 1 and selected[0]["focused"]
    assert selected[0]["name"].startswith("1, ")
    assert f"White: {white}" in selected[0]["name"] and f"Black: {black}" in selected[0]["name"]
    assert score in selected[0]["name"]
    checks.setdefault("selected_fixture_metadata", []).append({
        "source": source_name, "event": event, "score": score, "plies": plies,
        "focused_row": selected[0]["name"],
    })
    key("Escape")
    wait(lambda: not any(n["role"] == "label" and n["name"] == event for n in nodes())
         and "Source game preview" in focused(),
         "Clearing selected record left stale event detail")


def assert_unique_format_labels(names):
    # Actual accessible labels, not just substring presence. A GPUI call-site
    # collision can panic in debug or silently omit a heading in release.
    observed = nodes()
    for name in names:
        matches = [n for n in observed if n["role"] == "label" and (n["name"] == name or n["text"] == name)]
        assert len(matches) == 1, f"Expected one accessible label {name!r}, got {len(matches)}"
    checks.setdefault("format_suite_unique_labels", []).append(list(names))


def comparison_action_bounds():
    data, accessibles = at.tree(app)
    matches = []
    for item, node in zip(data, accessibles):
        if item["name"] != "Start format benchmark" or item["role"] != "push button":
            continue
        component = node.get_component_iface()
        assert component is not None, "Primary comparison action lacks geometry"
        rect = component.get_extents(at.Atspi.CoordType.WINDOW)
        matches.append({"name": item["name"], "role": item["role"], "x": rect.x,
                        "y": rect.y, "width": rect.width, "height": rect.height})
    assert len(matches) == 1, "Comparison must have one real primary action"
    return matches[0]


def assert_comparison_pinned_action(scale, focused_name, prior=None):
    width, height = window_size()
    minimum = int(42 * scale / 100)
    def observed():
        action = comparison_action_bounds()
        control = focused_control_rect(focused_name)
        if not in_viewport(action, width, height, minimum):
            return None
        if not in_viewport(control, width, height, minimum):
            return None
        if control["name"] != action["name"] and control["y"] + control["height"] > action["y"] - 2:
            return None
        # It stays in the bottom strip while the settings pane scrolls.
        if action["y"] < height * .67 or (prior and action != prior):
            return None
        return {"window": [width, height], "scale": scale, "action": action, "focused": control}
    evidence = wait(observed, f"Persistent comparison action/focus overlap at {scale}% beside {focused_name}", 5)
    checks.setdefault("comparison_action_strip_geometry", []).append(evidence)
    return evidence["action"]


def assert_format_summary_visible():
    # These are real accessible summary labels, not matching buried detailed
    # query cards. Both must be in the client viewport at the same time.
    width, height = window_size()
    names = ("PGN — Verified", "PlyByte — Verified")
    def visible():
        data, accessibles = at.tree(app)
        bounds = {}
        for item, node in zip(data, accessibles):
            name = item["name"] if item["name"] in names else item["text"]
            if item["role"] != "label" or name not in names:
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            rect = component.get_extents(at.Atspi.CoordType.WINDOW)
            value = {"name": name, "role": item["role"], "x": rect.x, "y": rect.y,
                     "width": rect.width, "height": rect.height}
            if in_viewport(value, width, height, 16):
                bounds[name] = value
        return bounds if len(bounds) == len(names) else None
    observed = wait(visible, "Both format summary rows not simultaneously visible", 5)
    checks.setdefault("format_suite_summary_geometry", []).append(
        {"window_width": width, "window_height": height, "rows": observed})


def assert_table_measurements_separate(expected_count):
    # Inspect actual sibling label geometry in the wide result table. The
    # previous 1160px screenshot painted throughput over the adjacent rank.
    # Every readable measurement must occupy its own non-overlapping column.
    width, height = window_size()
    def observed():
        data, accessibles = at.tree(app)
        reads, ranks = [], []
        for item, node in zip(data, accessibles):
            name = item["name"] or item["text"] or ""
            if item["role"] != "label":
                continue
            read = "games/s" in name and re.match(r"^[0-9]", name) is not None
            rank = re.fullmatch(r"(?:Time vs fastest: )?(?:Fastest|[0-9]+\.[0-9]{2}×)", name) is not None
            if not read and not rank:
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            r = component.get_extents(at.Atspi.CoordType.WINDOW)
            rect = {"name":name,"role":"label","x":r.x,"y":r.y,"width":r.width,"height":r.height}
            if in_viewport(rect,width,height,16):
                (reads if read else ranks).append(rect)
        if len(reads) != expected_count or len(ranks) != expected_count:
            return None
        pairs = list(zip(sorted(reads,key=lambda r:r["y"]), sorted(ranks,key=lambda r:r["y"])))
        if not all(a["x"]+a["width"] <= b["x"]+2 and a["y"] < b["y"]+b["height"]
                   and b["y"] < a["y"]+a["height"] for a,b in pairs):
            return None
        return pairs
    checks.setdefault("format_suite_table_separation", []).append({
        "window":[width,height],"rows":wait(observed,"Measured read and rank cells overlap or are not fully visible",5)})


def navigate(name, reverse=False):
    # Geometry is checked after each actual Tab/Shift+Tab focus change,
    # including buttons passed through en route to the named target.
    for _ in range(50):
        if name in focused():
            if focus_geometry_minheight is not None:
                assert_focus_visible(name, focus_geometry_minheight)
            return
        key("shift+Tab" if reverse else "Tab")
        time.sleep(.15)
        if focus_geometry_minheight is not None:
            observed = focused_control_rect()
            if observed is not None:
                assert_focus_visible(observed["name"], focus_geometry_minheight)
    raise AssertionError(f"{'Shift+Tab' if reverse else 'Tab'} did not reach {name}; focused={focused()}")


def press(name):
    navigate(name)
    key("Return")


def native_chooser_tree(win):
    """Find the actual mapped GTK/portal chooser in this private AT-SPI bus."""
    title = xdo("getwindowname", win)
    candidates = []
    try:
        pid_app = at.app_for_pid(int(xdo("getwindowpid", win)))
        if pid_app is not None:
            candidates.append(pid_app)
    except (subprocess.CalledProcessError, ValueError):
        pass
    desktop = at.Atspi.get_desktop(0)
    for index in range(min(desktop.get_child_count(), 30)):
        candidate = desktop.get_child_at_index(index)
        if candidate is not None and candidate not in candidates:
            candidates.append(candidate)
    for candidate in candidates:
        data, accessibles = at.tree(candidate)
        for item, node in zip(data, accessibles):
            if (item["name"] == title and item["showing"]
                    and item["role"] in ("dialog", "file chooser", "frame", "window")):
                return at.tree(node)
    return None


def native_named_control(win, name, roles):
    tree = native_chooser_tree(win)
    if tree is None:
        return None
    data, accessibles = tree
    geometry = dict(line.split("=", 1) for line in
                    xdo("getwindowgeometry", "--shell", win).splitlines() if "=" in line)
    width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])
    for item, node in zip(data, accessibles):
        if (item["name"] != name and item["text"] != name) or item["role"] not in roles or not item["showing"]:
            continue
        component = node.get_component_iface()
        if component is None:
            continue
        # Use the actual GTK accessibility component's window-relative bounds
        # rather than fixed coordinates or a simulated chooser.
        rect = component.get_extents(at.Atspi.CoordType.WINDOW)
        if (rect.width > 0 and rect.height > 0 and rect.x >= 0 and rect.y >= 0
                and rect.x + rect.width <= width + 2 and rect.y + rect.height <= height + 2):
            return item, node, rect
    return None


def click_native_control(win, control, count=1):
    _, _, rect = control
    xdo("mousemove", "--window", win, rect.x + rect.width // 2, rect.y + rect.height // 2)
    xdo("click", "--repeat", count, "--delay", 90, 1)


def selected_native_row(win, name, roles):
    control = native_named_control(win, name, roles)
    if control is None:
        return None
    item, node, _ = control
    if item["selected"]:
        return control
    # GTK may expose selection on a table-row ancestor instead of its cell.
    for _ in range(4):
        node = node.get_parent()
        if node is None:
            break
        role = node.get_role_name()
        if (role in ("table row", "table cell", "list item", "tree item")
                and node.get_state_set().contains(at.Atspi.StateType.SELECTED)):
            return control
        # A GTK tree table can expose its selected row through Selection
        # instead of setting SELECTED on the name cell. Verify the actual
        # selected accessible (or one of its descendants), not merely a
        # newly enabled Select button.
        if role in ("table", "tree table", "list", "tree"):
            selection = node.get_selection_iface()
            if selection:
                for index in range(min(selection.get_n_selected_children(), 20)):
                    selected = selection.get_selected_child(index)
                    if selected is not None:
                        data, _ = at.tree(selected)
                        if any(item["role"] in roles and (item["name"] == name or item["text"] == name)
                               for item in data):
                            return control
            break
    return None


def choose_native_folder(win, path):
    """Select the actual directory row, not an uncommitted location entry."""
    rows = ("table cell", "table row", "list item", "tree item", "icon")
    tree = wait(lambda: native_chooser_tree(win), "No accessible native folder chooser")
    checks["folder_chooser_initial_tree"] = tree[0][:150]
    # GTK's Select Folder dialog can start on Recent; its path entry appends
    # a slash while leaving Select disabled. The preceding real source dialog
    # established this fixture's unique temporary parent in Recent. Open that
    # actual directory row instead, then select its exact child. If the chooser
    # is already showing the parent, the child is directly selectable.
    parent = native_named_control(win, path.parent.name, rows)
    child = native_named_control(win, path.name, rows)
    if parent is None and child is None:
        recent = native_named_control(win, "Recent", (*rows, "label", "push button", "list box"))
        if recent is not None:
            click_native_control(win, recent)
        parent = wait(lambda: native_named_control(win, path.parent.name, rows),
                      f"Native folder chooser lacks fixture parent {path.parent.name}")
    if parent is not None:
        click_native_control(win, parent, count=2)
        child = wait(lambda: native_named_control(win, path.name, rows),
                     f"Native folder chooser lacks child {path.name}")
    if child is None:
        raise AssertionError(f"Native folder chooser lacks exact directory row {path.name}")
    click_native_control(win, child)
    wait(lambda: selected_native_row(win, path.name, rows),
         f"Native directory row {path.name} was not selected")
    select = wait(lambda: (control if (control := native_named_control(win, "Select", ("push button", "button")))
                           and control[0]["enabled"] and control[0]["sensitive"] else None),
                  "Native Select button did not become enabled")
    checks["folder_chooser_selected_tree"] = native_chooser_tree(win)[0][:150]
    subprocess.run(["import", "-window", win, str(out / "native-folder-selected.png")], check=True)
    click_native_control(win, select)


def dialog(title, path=None, folder=False):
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
    elif folder:
        try:
            choose_native_folder(win, path)
        except Exception:
            try:
                tree = native_chooser_tree(win)
                if tree:
                    checks["folder_chooser_failure_tree"] = tree[0][:150]
            except Exception as diagnostic_error:
                checks["folder_chooser_diagnostic_error"] = str(diagnostic_error)
            subprocess.run(["import", "-window", win, str(out / "native-dialog-failure.png")], check=False)
            raise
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


def screenshot(name, expected_size=None):
    # AT-SPI can expose the new tree before the compositor paints. Retain only
    # a real, nonblank rendered frame and fail explicitly if none arrives.
    path = out / name
    for _ in range(12):
        subprocess.run(["import", "-window", main_window, str(path)], check=True)
        variance = float(subprocess.check_output([
            "identify", "-format", "%[fx:standard_deviation]", str(path)
        ], text=True))
        if variance > 0.005:
            if expected_size is not None:
                with Image.open(path) as frame:
                    assert frame.size == expected_size, f"Clipped actual screenshot {name}: {frame.size}, expected {expected_size}"
            return
        time.sleep(.25)
    raise AssertionError(f"No nonblank rendered screenshot: {name}")


def assert_visible_toolbar_icons(name, appearance):
    """Semantic buttons alone are insufficient: verify actual visible glyph ink.

    Use exact live AT-SPI client bounds and the middle half of each button,
    excluding its border/focus ring. This detects the real blank asset-source
    regression even when the entire nonblank window and keyboard tests pass.
    """
    expected = ("Smaller text", "Larger text", appearance)

    def painted():
        data, accessibles = at.tree(app)
        width, height = window_size()
        bounds = {}
        for item, node in zip(data, accessibles):
            if item["name"] not in expected or item["role"] != "push button":
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            rect = component.get_extents(at.Atspi.CoordType.WINDOW)
            value = {"name": item["name"], "role": item["role"], "x": rect.x,
                     "y": rect.y, "width": rect.width, "height": rect.height}
            if in_viewport(value, width, height, 40):
                bounds[item["name"]] = value
        if len(bounds) != len(expected):
            return None
        screenshot(name)
        measures = {}
        with Image.open(out / name) as frame:
            if frame.size != (width, height):
                return None
            for button, rect in bounds.items():
                x, y, w, h = (rect[k] for k in ("x", "y", "width", "height"))
                crop = frame.crop((x+w//4, y+h//4, x+3*w//4, y+3*h//4)).convert("L")
                pixels = sorted(crop.getdata())
                background = pixels[len(pixels)//2]
                ink = sum(abs(value-background) >= 45 for value in pixels)
                minimum = max(8, round(w*h*.004))
                measures[button] = {**rect, "contrast_pixels": ink, "minimum": minimum}
                if ink < minimum:
                    return None
        return measures

    observed = wait(painted, f"Blank or insufficiently visible toolbar icon in {name}", 6)
    checks.setdefault("toolbar_visible_ink", []).append({"screenshot":name, "buttons":observed})


def assert_welcome_task_icons(name):
    # The actual aa7e452 welcome image had 499 contrasting pixels in
    # the Convert glyph and zero in the corresponding Compare glyph.
    # Locate both title labels and inspect the same icon-only region above
    # each title in the actual 100% desktop screenshot (not whole card).
    expected = ("Convert chess databases", "Benchmark databases")
    def painted():
        data, accessibles = at.tree(app)
        width, height = window_size()
        boxes = {}
        for item, node in zip(data, accessibles):
            if item["name"] not in expected or item["role"] != "label":
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            r = component.get_extents(at.Atspi.CoordType.WINDOW)
            if r.x >= 0 and r.y >= 54 and r.x + 42 <= width:
                boxes[item["name"]] = (r.x, r.y)
        if len(boxes) != 2:
            return None
        screenshot(name)
        observed = {}
        with Image.open(out / name) as frame:
            if frame.size != (width, height):
                return None
            for label, (x, y) in boxes.items():
                crop = frame.crop((x, y - 52, x + 42, y - 8)).convert("L")
                pixels = sorted(crop.getdata())
                background = pixels[len(pixels)//2]
                ink = sum(abs(value-background) >= 45 for value in pixels)
                if ink < 24:
                    return None
                observed[label] = {"x": x, "y": y, "contrast_pixels": ink}
        return observed
    checks["welcome_task_visible_icons"] = wait(
        painted, "One welcome task glyph is blank or not visible", 6)


def assert_filled_success_badge(name, dark, scale):
    # Actual paint check: the locked toolkit Label overrides a Tag's text
    # color, so testing palette arithmetic alone missed white-on-green text.
    # Find the exact visible status label, inspect its client-coordinate
    # pixels, and require both the admitted fill and glyph foreground.
    expected_bg = (0x12, 0x3d, 0x2b) if dark else (0xe7, 0xf7, 0xed)
    expected_fg = (0xa7, 0xf3, 0xd0) if dark else (0x14, 0x53, 0x2d)
    width, height = window_size()
    def visible():
        data, accessibles = at.tree(app)
        for item, node in zip(data, accessibles):
            if item["role"] != "label" or item["name"] != "Verified":
                continue
            component = node.get_component_iface()
            if component is None:
                continue
            r = component.get_extents(at.Atspi.CoordType.WINDOW)
            box = {"name": item["name"], "role": item["role"], "x": r.x,
                   "y": r.y, "width": r.width, "height": r.height}
            if in_viewport(box, width, height, 16):
                return box
        return None
    # This contrast check is not a focus-reveal test. Native manual scrolling
    # is appropriate to bring an informational result label into view at 200%.
    box = visible()
    for _ in range(30):
        if box is not None:
            break
        xdo("mousemove", "--window", main_window, 5, height//2)
        xdo("click", "--repeat", 2, 5)
        time.sleep(.12)
        box = visible()
    assert box is not None, "Verified result label not visible for actual contrast check"
    def close(a,b):
        return max(abs(x-y) for x,y in zip(a,b)) <= 4
    def luminance(rgb):
        s = [v/255 for v in rgb]
        linear = [v/12.92 if v<=.04045 else ((v+.055)/1.055)**2.4 for v in s]
        return sum(a*b for a,b in zip(linear, (.2126,.7152,.0722)))
    def painted():
        screenshot(name)
        with Image.open(out / name) as frame:
            if frame.size != (width,height):
                return None
            x,y,w,h = (box[k] for k in ("x","y","width","height"))
            pixels = list(frame.convert("RGB").crop((x,y,x+w,y+h)).getdata())
        bg = [p for p in pixels if close(p,expected_bg)]
        fg = [p for p in pixels if close(p,expected_fg)]
        if len(bg) < 16 or len(fg) < 8:
            return None
        # Use actual sampled colors, not just the source's declared values.
        bg_color = max(set(bg), key=bg.count)
        fg_color = max(set(fg), key=fg.count)
        a,b = sorted((luminance(bg_color),luminance(fg_color)))
        ratio = (b+.05)/(a+.05)
        assert ratio >= 4.5, f"Rendered semantic badge contrast {ratio:.2f}:1"
        return {"screenshot":name,"dark":dark,"scale":scale,"bounds":box,
                "background":bg_color,"foreground":fg_color,"background_pixels":len(bg),
                "foreground_pixels":len(fg),"ratio":ratio}
    observed = wait(painted, f"Semantic badge pixels missing in {name}", 6)
    checks.setdefault("semantic_badge_contrast", []).append(observed)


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
        proc = subprocess.Popen([str(desktop)], cwd=directory, stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                                env={**os.environ, "RUST_BACKTRACE": "1"})
        app = wait(lambda: at.app_for_pid(proc.pid), "No accessible GPUI application", 35)
        main_window = wait(lambda: windows("^PlyBridge.*Convert$"), "No GPUI window")[0]
        xdo("windowsize", main_window, 1160, 820)
        xdo("windowfocus", "--sync", main_window)
        wait(lambda: has("Open source…") and has("Convert chess databases") and has("Files stay on your device."), "Initial source-first workspace missing")
        assert not has("Choose destination…") and not has("Start conversion") and not has("Source game preview"), "Inactive conversion controls in welcome state"
        checks["empty_source_first"] = True
        assert_visible_toolbar_icons("desktop-welcome.png", "Dark appearance")
        assert_welcome_task_icons("desktop-welcome.png")
        # New welcome task is a real second entry point, not decorative copy.
        assert enabled_button("Compare database formats")
        press("Compare database formats")
        wait(lambda: selected_format("Compare formats") and has("Start format benchmark"), "Welcome comparison entry did not open the actual tool")
        press("Convert")
        wait(lambda: selected_format("Convert") and enabled_button("Open source…"), "Welcome conversion entry did not restore")
        checks["welcome_both_real_tasks"] = True
        baseline_windows = set(windows(".*"))
        # A real open dialog is cancelled, then reopened using keyboard traversal.
        press("Open source…")
        dialog("Open source")
        wait(lambda: "Open source…" in focused(), "Focus not restored after cancelling source dialog")
        checks["cancel_open_focus"] = True
        # A real recognized extension with an invalid native body must produce
        # a recoverable inspection error, not a fake empty or usable preview.
        invalid_source = directory / "invalid.pbyte"
        invalid_source.write_bytes(b"\x00\xffinvalid native database\x00")
        invalid_hash = hashlib.sha256(invalid_source.read_bytes()).hexdigest()
        press("Open source…")
        dialog("Open source", invalid_source)
        wait(lambda: has("Inspection failed:") and enabled_button("Open source…"), "Invalid source recovery missing")
        assert not has("Start conversion") and not has("Choose destination…")
        assert hashlib.sha256(invalid_source.read_bytes()).hexdigest() == invalid_hash
        screenshot("desktop-inspection-error.png")
        assert has("this file could not be opened") and not has("failed to fill whole buffer")
        press("Show technical details")
        wait(lambda: has("failed to fill whole buffer"), "Original native inspection error hidden")
        press("Hide technical details")
        wait(lambda: not has("failed to fill whole buffer"), "Raw native error did not collapse")
        checks["inspection_error_recovery"] = True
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
        screenshot("desktop-destination-ready.png")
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
        # Additional authored realistic-length preview: 24 distinct game
        # headers, three legal opening sequences and distinct results. Not a
        # replacement for any small strict conversion or receipt fixture.
        populated = directory / "populated-preview.pgn"
        openings = ["1. e4 e5 2. Nf3 Nc6", "1. d4 d5 2. c4 e6", "1. Nf3 Nf6 2. g3 d5"]
        results = ["1-0", "0-1", "1/2-1/2"]
        corpus = []
        for index in range(1, 25):
            seq = openings[(index - 1) % len(openings)]
            score = results[(index - 1) % len(results)]
            event = f"Training round {index:02} — long event name for complete preview metadata"
            corpus.append(
                f'[Event "{event}"]\n[Site "PlyBridge synthetic"]\n'
                f'[Date "2026.01.{index:02}"]\n[Round "{index}"]\n'
                f'[White "Synthetic White {index:02}"]\n[Black "Synthetic Black {index:02}"]\n'
                f'[Result "{score}"]\n\n{seq} {score}\n\n'
            )
        populated.write_text("".join(corpus), encoding="utf-8")
        populated_hash = hashlib.sha256(populated.read_bytes()).hexdigest()
        press("Open source…")
        dialog("Open source", populated)
        wait(lambda: has("Synthetic White 01") and has("Game preview · 24 records"), "Populated 24-game preview not displayed")
        screenshot("desktop-populated-preview.png")
        # A selected row shows the full names without modal navigation or
        # changing table focus. Exercise the actual grid's native arrow keys.
        navigate("Source game preview")
        key("Down")
        wait(lambda: has("Synthetic White 01 — Synthetic Black 01"), "Full selected player names missing")
        wait(lambda: any(n["role"] == "label" and n["name"] == "Training round 01 — long event name for complete preview metadata" for n in nodes()), "Full selected event label missing")
        assert_preview_focus(1)
        screenshot("desktop-preview-selected.png")
        key("Down")
        wait(lambda: has("Synthetic White 02 — Synthetic Black 02"), "Selected preview did not track next row")
        assert not has("Synthetic White 01 — Synthetic Black 01")
        assert_preview_focus(2)
        key("Escape")
        wait(lambda: not has("Synthetic White 02 — Synthetic Black 02"), "Clearing preview selection left stale details")
        assert_preview_focus()
        # Check the same actual selection after a user-requested narrow and
        # enlarged-text reflow, not only at default size. Keep the table
        # itself in view as its surrounding details appear and disappear.
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Narrow preview window not settled")
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), f"Preview text size {percent}% did not settle")
        navigate("Source game preview")
        key("Down")
        wait(lambda: has("Synthetic White 01 — Synthetic Black 01"), "Enlarged/narrow selected preview missing")
        assert_preview_focus(1, 200)
        screenshot("desktop-preview-selected-narrow-200.png")
        key("Down")
        wait(lambda: has("Synthetic White 02 — Synthetic Black 02"), "Enlarged selected preview did not advance")
        assert_preview_focus(2, 200)
        key("Escape")
        wait(lambda: not has("Synthetic White 02 — Synthetic Black 02"), "Enlarged selection did not clear")
        assert_preview_focus(scale=200)
        for percent in (175, 150, 125, 100):
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), f"Preview text size {percent}% did not restore")
        xdo("windowsize", main_window, 1720, 920)
        wait(lambda: window_size() == (1720, 920), "Wide preview window not settled")
        navigate("Source game preview")
        key("Down")
        wait(lambda: has("Synthetic White 01 — Synthetic Black 01"), "Wide selected preview not restored")
        assert_preview_focus(1)
        assert any(n["role"] == "column header" and n["name"] == "Event" for n in nodes()), "Wide preview lost event column"
        screenshot("desktop-preview-selected-wide.png", (1720, 920))
        key("Escape")
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size() == (1160, 820), "Preview default window not restored")
        checks["selected_preview_full_text"] = True
        checks["selected_preview_narrow_200"] = True
        assert hashlib.sha256(populated.read_bytes()).hexdigest() == populated_hash
        checks["populated_real_game_preview"] = True
        # Select the fresh SCID folder destination in the same real workspace.
        si4_source = directory / "si4-source.pgn"
        si4 = directory / "converted.scid4"
        si4_source.write_text('[Event "SCID family fixture"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 $1 {Center} (1. d4 d5) e5 1-0\n', encoding="utf-8")
        press("Open source…")
        dialog("Open source", si4_source)
        assert_selected_event("si4-source.pgn", "SCID family fixture",
                              "White wins, 1–0", 2, "Alice", "Bob")
        press("SCID folder")
        wait(lambda: selected_format("SCID folder"), "SCID destination format missing")
        press("Choose destination…")
        dialog("Choose a new SCID database folder name", si4)
        wait(lambda: has("Ready to convert."), "SCID destination preflight missing")
        press("Start conversion")
        wait(lambda: has("Completed: 1 record; verification passed; 0 lost fields."), "SCID GUI conversion did not complete")
        assert {p.name for p in si4.iterdir()} == {"database.si4", "database.sg4", "database.sn4"}
        checks["keyboard_scid4_folder"] = verify(si4_source, si4)
        screenshot("desktop-scid4.png")
        assert_filled_success_badge("desktop-success-light100.png", False, 100)
        press("Dark appearance")
        wait(lambda: has("Light appearance"), "Dark badge theme missing")
        assert_filled_success_badge("desktop-success-dark100.png", True, 100)
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), "Badge scale not enlarged")
        assert_filled_success_badge("desktop-success-dark200.png", True, 200)
        press("Light appearance")
        wait(lambda: has("Dark appearance"), "Light badge theme missing")
        assert_filled_success_badge("desktop-success-light200.png", False, 200)
        for percent in (175, 150, 125, 100):
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), "Badge scale not restored")
        press("Benchmark queries")
        wait(lambda: has("6/6 query workloads verified"), "Representative query benchmark failed", 45)
        wait(lambda: has("Query benchmark"), "Query-only results panel missing")
        assert has("Count / stats:") and has("First page:") and has("Games:")
        assert has("Back to conversion") and not has("Choose destination…") and not has("Start conversion"), "Inactive conversion inspector leaked into query report"
        assert_query_header_visible(100)
        assert not has("Previous conversion") and not has("Verified conversion:"), "Prior conversion crowded current query result"
        press("Show technical details")
        wait(lambda: has("Previous conversion") and has("Verified conversion:"), "Previous receipt missing from disclosure")
        press("Hide technical details")
        checks["keyboard_query_benchmark"] = True
        screenshot("desktop-query-benchmark.png")
        assert has("Export earlier conversion receipt") and has("Save query benchmark receipt…"), "Current and earlier receipt actions are ambiguous"
        query_receipt = directory / "desktop-query-report.json"
        press("Save query benchmark receipt…")
        dialog("Save benchmark receipt", query_receipt)
        wait(lambda: has("Benchmark receipt saved.") and query_receipt.is_file(), "Query receipt not saved")
        wait(lambda: "Save query benchmark receipt…" in focused(), "Query receipt chooser focus not restored")
        query_report = json.loads(query_receipt.read_text())
        assert len(query_report["cases"]) == 6 and all(c["full_membership_verified"] for c in query_report["cases"])
        assert has("6/6 query workloads verified"), "Save action replaced current benchmark identity"
        checks["keyboard_query_receipt"] = True
        screenshot("desktop-query-benchmark-saved.png")
        # Export the older conversion separately and return through Compare.
        # Neither the separate suite nor the receipt feedback is allowed to
        # replace the most recent Convert benchmark's identity.
        earlier = directory / "desktop-earlier-conversion.json"
        press("Export earlier conversion receipt")
        dialog("Export receipt", earlier)
        wait(lambda: has("Earlier conversion receipt exported.") and earlier.is_file(), "Earlier conversion receipt not saved")
        wait(lambda: "Export earlier conversion receipt" in focused(), "Earlier conversion receipt chooser focus not restored")
        earlier_report = json.loads(earlier.read_text())
        assert earlier_report["outcome"] == "completed" and earlier_report["verification"]["equal"]
        assert "cases" not in earlier_report
        assert has("6/6 query workloads verified")
        press("Compare formats")
        wait(lambda: selected_format("Compare formats") and has("Start format benchmark"), "Mode switch failed")
        assert not has("query workloads verified") and not has("Earlier conversion receipt exported.")
        press("Convert")
        wait(lambda: selected_format("Convert") and has("6/6 query workloads verified"), "Convert benchmark was not restored")
        assert has("Earlier conversion receipt exported.") and has("Save query benchmark receipt…")
        # Back retains the completed route and the exact current query receipt,
        # and reopening does not rerun the benchmark or change its feedback.
        press("Back to conversion")
        wait(lambda: has("View query results") and has("Start conversion") and has("converted.scid4"), "Conversion state not restored")
        assert not has("Save query benchmark receipt…") and not has("query workloads verified")
        wait(lambda: "View query results" in focused(), "Return-to-results focus not restored")
        press("View query results")
        wait(lambda: has("Save query benchmark receipt…") and has("Earlier conversion receipt exported."), "Saved query result lost after reopening")
        assert not has("Start conversion")
        assert_button_visible("Save query benchmark receipt…", 44)
        checks["query_view_route_roundtrip"] = True
        # At 200% the current Save remains reachable by keyboard and fully in
        # view, with no inactive destination panel or horizontal-page scroll.
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Query result narrow window not restored")
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), "Query result scale not applied")
        assert_query_header_visible(200)
        navigate("Save query benchmark receipt…")
        assert_focus_visible("Save query benchmark receipt…", 88)
        screenshot("desktop-query-benchmark-narrow-200.png")
        for percent in (175, 150, 125, 100):
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), "Query result scale not restored")
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size() == (1160, 820), "Query result default width not restored")
        press("Back to conversion")
        wait(lambda: has("View query results") and has("More drivers…"), "Convert tools not restored")
        checks["benchmark_mode_isolation"] = True
        # Actual bundled standalone MIT helper, selected from the app's
        # trusted test installation beside the desktop executable.
        assert (desktop.parent / "brett-format-driver").is_file()
        press("More drivers…")
        press("Brett: write fresh CBH…")
        brett = directory / "verified-cbh-folder"
        dialog("Choose new verified Brett output folder name", brett)
        wait(lambda: has("Brett writer Completed; exact portable verification passed."), "Brett GUI writer did not complete", 45)
        assert has("Output created. Choose a new destination") and not has("Cannot start: Destination already exists"), "Old completed route collision obscured new Brett result"
        assert disabled_button("Start conversion"), "Completed prior destination became writable"
        assert has("Output: verified-cbh-folder")
        result = json.loads(subprocess.check_output([str(cli), "--json", "verify-brett-write", str(si4_source), str(brett), "--destination-format", "cbh"], text=True))
        assert result["logical"]["equal"] and result["logical"]["source_records"] == 1
        checks["keyboard_brett_writer"] = True
        screenshot("desktop-brett-writer.png")
        brett_receipt = directory / "desktop-brett-writer-receipt.json"
        press("Export Brett receipt")
        dialog("Export Brett writer receipt", brett_receipt)
        wait(lambda: has("Brett receipt exported.") and brett_receipt.is_file(), "Brett writer receipt not saved")
        wait(lambda: "Export Brett receipt" in focused(), "Brett receipt chooser focus not restored")
        saved_brett = json.loads(brett_receipt.read_text())
        assert saved_brett["outcome"] == "completed" and saved_brett["verification"]["logical"]["equal"]
        assert has("Brett writer Completed; exact portable verification passed.")
        checks["keyboard_brett_writer_receipt"] = True
        press("Hide more drivers")
        # Select the bundled independent helper for a truly comparable
        # comment-free export workflow. No native chooser should be needed.
        bench_source = directory / "benchmark-source.pgn"
        bench_source.write_text('[Event "Brett benchmark fixture"]\n[Site "Lab"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 e5 1-0\n', encoding="utf-8")
        press("Open source…")
        dialog("Open source", bench_source)
        assert_selected_event("benchmark-source.pgn", "Brett benchmark fixture",
                              "White wins, 1–0", 2, "Alice", "Bob")
        press("More drivers…")
        press("Compare Brett export…")
        wait(lambda: has("Benchmark completed: 1 record; 2 measured driver lanes."), "Bundled Brett benchmark did not complete without a chooser", 45)
        # Both separate lane measurement labels must be present to assistive
        # technology, even if their text is identical. GPUI debug aborts on
        # duplicate accessibility IDs; optimized builds can silently omit one.
        wait(lambda: has("Brett independent format helper (caller-selected)") and sum(1 for n in nodes() if (n["name"] or "").startswith("Verified · ")) == 2, "Independent export lanes not both verified and accessible")
        assert not has("Not equivalent / failed") and not has("Not ranked")
        checks["keyboard_bundled_brett_benchmark"] = True
        screenshot("desktop-brett-benchmark.png")
        compare_receipt = directory / "desktop-brett-export-report.json"
        press("Save benchmark receipt…")
        dialog("Save benchmark receipt", compare_receipt)
        wait(lambda: has("Benchmark receipt saved.") and compare_receipt.is_file(), "Comparison receipt not saved")
        wait(lambda: "Save benchmark receipt…" in focused(), "Comparison receipt chooser focus not restored")
        exported = json.loads(compare_receipt.read_text())
        assert exported["reference_records"] == 1 and len(exported["lanes"]) == 2
        assert all(lane["status"] == "valid" and lane["trials"] for lane in exported["lanes"])
        assert has("Benchmark completed: 1 record; 2 measured driver lanes."), "Save action replaced comparison identity"
        checks["keyboard_comparison_receipt"] = True
        screenshot("desktop-brett-benchmark-saved.png")
        press("Hide more drivers")
        # Application theme only, no system preference changes.
        if has("Dark appearance"):
            press("Dark appearance")
        wait(lambda: has("Light appearance"), "Dark appearance state missing")
        assert_visible_toolbar_icons("desktop-dark.png", "Light appearance")
        checks["dark_appearance"] = True
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), f"No {percent}% text state")
        assert_visible_toolbar_icons("desktop-dark-200.png", "Light appearance")
        # Require *visual viewport containment*, not semantic focus alone.
        # At 200% every normal route button is at least 88 logical pixels high
        # and wide; tolerate four pixels of borders/rounding.
        focus_geometry_minheight = 84
        navigate("Open source…")
        navigate("Choose destination…")
        screenshot("desktop-dark-200-destination-focus.png")
        navigate("Show technical details")
        screenshot("desktop-dark-200-technical-focus.png")
        # Reverse Tab through the route, then expand nested driver choices.
        # We only focus these controls, not activate any destructive workflow.
        navigate("More drivers…", reverse=True)
        key("Return")
        wait(lambda: has("Hide more drivers"), "Nested driver actions did not expand")
        for name in ("Compare SCID writers…", "Compare PGN export…",
                     "Compare Brett export…", "Brett: write fresh CBH…",
                     "Brett: write 2CBH (no annotations)…", "Brett: write fresh SI4…"):
            navigate(name)
        screenshot("desktop-dark-200-driver-focus.png")
        navigate("Hide more drivers", reverse=True)
        key("Return")
        wait(lambda: has("More drivers…"), "Nested driver actions did not collapse")
        navigate("Show technical details")
        # Deliberate user wheel scrolling while keeping focus is permitted.
        # This check is separate from all keyboard reveal assertions; it
        # actually scrolls away from the focused control and never into it.
        width, height = window_size()
        xdo("mousemove", "--window", main_window, 20, 20)
        xdo("click", "--repeat", 15, 4)
        wait(lambda: (rect := focused_control_rect("Show technical details")) is not None
             and rect["y"] + rect["height"] > height + 2,
             "Manual wheel scrolling was snapped back to keyboard focus", 5)
        time.sleep(.6)
        manual_rect = focused_control_rect("Show technical details")
        assert manual_rect is not None and manual_rect["y"] + manual_rect["height"] > height + 2
        checks["manual_scroll_preserved"] = manual_rect
        # New keyboard focus reveals its own bounds again, without any
        # harness scrolling into view, and focus stays on the correct control.
        navigate("Open source…")
        # Inspect a real previously verified CBH output to qualify the nested
        # optional driver chooser and fidelity policy at 200% as well.
        cbh_header = next(brett.rglob("*.cbh"))
        key("Return")
        dialog("Open source", cbh_header)
        wait(lambda: has("ChessBase CBH") and has("Choose installed CBTool…"), "CBH optional driver route missing")
        navigate("Choose installed CBTool…")
        navigate("Allow playable-game export")
        navigate("More drivers…")
        key("Return")
        wait(lambda: has("Compare ChessBase export…"), "Nested CBH comparison missing")
        navigate("Compare ChessBase export…")
        navigate("Show technical details")
        screenshot("desktop-dark-200-cbh-focus.png")
        checks["text_200"] = True
        # Leave 200% containment assertion only after reaching the header;
        # each subsequent scale change uses its own physical-size floor.
        navigate("Smaller text")
        for percent in (175, 150, 125, 100):
            focus_geometry_minheight = int(percent * .44) - 4
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), f"No {percent}% text state")
            assert_focus_visible("Smaller text", focus_geometry_minheight)
        press("Light appearance")
        wait(lambda: has("Dark appearance"), "Light appearance state missing")
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Narrow window not settled")
        assert_focus_visible("Dark appearance", focus_geometry_minheight)
        navigate("Open source…")
        screenshot("desktop-narrow.png")
        navigate("Choose destination…")
        navigate("Show technical details")
        screenshot("desktop-narrow-technical-focus.png")
        xdo("windowsize", main_window, 1160, 820)
        checks["narrow_route_focus"] = True
        focus_geometry_minheight = None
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
        assert_selected_event("cancel-source.pgn", "Cancellation fixture",
                              "Result missing", 4, "?", "?")
        press("Choose destination…")
        dialog("Choose destination", cancelled)
        wait(lambda: has("Ready to convert."), "Cancellation destination preflight missing")
        press("Start conversion")
        wait(lambda: has("Cancel operation") and has("Working on database"), "No real active-workspace Cancel button during conversion")
        assert not has("Choose destination…") and not has("Start conversion"), "Inactive route controls crowd the real running state"
        screenshot("desktop-conversion-running.png")
        press("Cancel operation")
        # The worker may acknowledge immediately. If the intermediate state
        # remains observable, it must never invite another cancel request.
        wait(lambda: has("Cancelling…") or has("Cancelled"), "No cancelling or cancelled state")
        if has("Cancelling…") and not has("Cancelled"):
            assert disabled_button("Cancelling…") or has("Cancelled"), "Repeat cancellation remained actionable"
            assert not has("Cancel operation") or has("Cancelled"), "Old cancel action reappeared"
        wait(lambda: has("Cancelled") and has("Verification not completed."), "No cancelled terminal outcome", 30)
        assert not has("0 lost fields · 0 excluded records"), "Cancelled operation claimed final zero loss"
        assert not cancelled.exists()
        assert not list(directory.glob(".plybridge-stage-*"))
        assert hashlib.sha256(long_source.read_bytes()).hexdigest() == long_hash
        checks["gui_cancel"] = True
        screenshot("desktop-cancelled.png")
        # Cancel a real read benchmark on the same sufficiently large actual
        # source; earlier cancelled conversion evidence remains separately
        # exportable, and no incomplete benchmark is fabricated as a receipt.
        press("Benchmark read")
        wait(lambda: has("Cancel operation") and has("Working on database"), "No active read benchmark cancellation action")
        press("Cancel operation")
        wait(lambda: has("Benchmark cancelled."), "Read benchmark did not report cancellation", 30)
        assert has("Export earlier conversion receipt") and not has("Save benchmark receipt…")
        assert not has("Benchmark completed:")
        assert hashlib.sha256(long_source.read_bytes()).hexdigest() == long_hash
        assert not cancelled.exists()
        checks["gui_benchmark_cancel"] = True
        screenshot("desktop-benchmark-cancelled.png")
        # Dedicated native same-corpus benchmark: real dialog, disabled
        # invalid configurations, two strict formats, and 200% keyboard.
        press("Compare formats")
        wait(lambda: has("Compare database formats"), "Dedicated format comparison workspace missing")
        assert selected_format("Compare formats")
        assert_unique_format_labels(("Compare database formats", "Source PGN", "Formats",
                                     "Scale and resources", "PGN baseline · always included"))
        assert disabled_button("Start format benchmark"), "Benchmark enabled without source"
        assert not has("Choose destination…"), "Conversion controls leaked into comparison workspace"
        screenshot("desktop-format-suite-welcome.png")
        suite_source = directory / "format-suite.pgn"
        suite_scratch = directory / "format-suite-scratch"
        suite_scratch.mkdir()
        suite_source.write_text(
            '[Event "Format suite"]\n[Site "Test"]\n[Date "2026.01.01"]\n[Round "1"]\n[White "Alice"]\n[Black "Bob"]\n[Result "1-0"]\n\n1. e4 e5 2. Nf3 Nc6 1-0\n\n'
            '[Event "Format suite"]\n[Site "Test"]\n[Date "2026.01.01"]\n[Round "2"]\n[White "Bob"]\n[Black "Alice"]\n[Result "1/2-1/2"]\n\n1. d4 d5 2. c4 e6 1/2-1/2\n',
            encoding="utf-8")
        suite_hash = hashlib.sha256(suite_source.read_bytes()).hexdigest()
        press("Open benchmark PGN…")
        dialog("Open benchmark PGN", suite_source)
        wait(lambda: has("format-suite.pgn"), "Benchmark PGN not selected")
        wait(lambda: "Open benchmark PGN…" in focused(), "Benchmark source focus not restored")
        press("Compare SCID4")
        wait(lambda: not selected_format("Compare SCID4"), "SCID4 comparison remained selected")
        press("Compare PlyByte")
        wait(lambda: disabled_button("Start format benchmark"), "Benchmark allowed baseline only")
        press("Compare PlyByte")
        wait(lambda: enabled_button("Start format benchmark"), "Two-format comparison unavailable")
        press("Up to 1M")
        wait(lambda: disabled_button("Start format benchmark"), "Million-game comparison allowed without chosen scratch")
        press("Up to 100K")
        press("Choose scratch folder…")
        dialog("Choose scratch folder", suite_scratch, folder=True)
        wait(lambda: has("Scratch: format-suite-scratch"), "Explicit scratch folder summary missing")
        assert_unique_format_labels(("Scratch: format-suite-scratch",))
        assert not has(str(suite_scratch)), "Default setup exposes unnecessary full scratch path"
        press("Resource options")
        wait(lambda: has("1 run") and has(str(suite_scratch)), "Resource options or full selected path missing")
        assert_unique_format_labels((f"Scratch: {suite_scratch}",))
        assert_unique_format_labels(("Source PGN", "Formats", "Scale and resources",
                                     "Maximum scratch space (not preallocated)", "Repeated measured read and query runs"))
        press("1 run")
        wait(lambda: has("2 GiB scratch limit · 1 run"), "Run selection not applied")
        press("Hide resource options")
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Narrow comparison setup not settled")
        focus_geometry_minheight = 40
        navigate("Open benchmark PGN…")
        action = assert_comparison_pinned_action(100, "Open benchmark PGN…")
        screenshot("desktop-format-suite-narrow-setup.png")
        navigate("Resource options")
        assert_comparison_pinned_action(100, "Resource options", action)
        navigate("Start format benchmark")
        assert_comparison_pinned_action(100, "Start format benchmark", action)
        screenshot("desktop-format-suite-narrow-action.png")
        focus_geometry_minheight = None
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size() == (1160, 820), "Comparison setup window not restored")
        for percent in (125, 150, 175, 200):
            press("Larger text")
            wait(lambda: has(f"Text size {percent}%"), f"Benchmark text scale {percent}% missing")
        focus_geometry_minheight = 84
        navigate("Open benchmark PGN…")
        action = assert_comparison_pinned_action(200, "Open benchmark PGN…")
        screenshot("desktop-format-suite-200.png")
        navigate("Resource options")
        assert_comparison_pinned_action(200, "Resource options", action)
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Narrow enlarged comparison not settled")
        navigate("Open benchmark PGN…")
        action = assert_comparison_pinned_action(200, "Open benchmark PGN…")
        screenshot("desktop-format-suite-narrow-200-pinned.png")
        navigate("Resource options")
        assert_comparison_pinned_action(200, "Resource options", action)
        navigate("Start format benchmark")
        assert_comparison_pinned_action(200, "Start format benchmark", action)
        # Tiny height deliberately switches the same button back into the
        # scroll document. Real Tab navigation must still expose the entire
        # action and it must remain unique.
        xdo("windowsize", main_window, 760, 560)
        wait(lambda: window_size() == (760, 560), "Tiny fallback comparison not settled")
        navigate("Open benchmark PGN…")
        width, height = window_size()
        assert not in_viewport(comparison_action_bounds(), width, height, 84), "Tiny fallback still pins action over content"
        navigate("Start format benchmark")
        assert in_viewport(comparison_action_bounds(), width, height, 84)
        checks["comparison_tiny_inline_action"] = True
        screenshot("desktop-format-suite-tiny-inline.png")
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size() == (1160, 820), "Comparison setup restore not settled")
        navigate("Start format benchmark")
        assert_comparison_pinned_action(200, "Start format benchmark")
        screenshot("desktop-format-suite-start-focus.png")
        key("Return")
        wait(lambda: has("Format comparison results") and has("Same corpus: 2 games"), "Native format comparison did not finish", 90)
        wait(lambda: has("Same corpus: 2 games") and has("PGN — Verified") and has("PlyByte — Verified"), "Same-corpus verified comparison evidence missing")
        assert has("Source unchanged.") and has("Temporary benchmark files removed.")
        assert not any(n["role"] == "label" and n["name"] == "Format comparison summary" for n in nodes()), "Redundant second result heading"
        assert not has("Scale and resources") and not has("Start format benchmark"), "Setup leaked into completed results workspace"
        assert has("Change settings") and has("Run again"), "No direct results-to-setup or rerun action"
        assert_unique_format_labels(("Format comparison results",
                                     "PGN — Verified", "PlyByte — Verified"))
        assert has("Storage:") and has("Full read:") and has("Queries — independently timed; not ranked")
        assert has("Time vs fastest: Fastest"), "No admitted comparable read timing"
        assert not has("Builder:"), "Technical evidence should not obscure comparison summary"
        assert hashlib.sha256(suite_source.read_bytes()).hexdigest() == suite_hash
        assert not list(suite_scratch.iterdir()), "Native format suite left temporary files"
        navigate("Show comparison evidence")
        assert_format_summary_visible()
        screenshot("desktop-format-suite-results.png")
        key("Return")
        wait(lambda: has("Builder:") and has("Opening explorer (first mainline occurrence)"), "Detailed query and driver evidence missing")
        assert_unique_format_labels(("Format comparison results",
                                     "PGN — Verified", "PlyByte — Verified",
                                     "PGN evidence — Verified", "PlyByte evidence — Verified"))
        assert has("Count / statistics:") and has("first page:")
        assert has("Canonical logical digest:")
        screenshot("desktop-format-suite-evidence.png")
        press("Hide comparison evidence")
        wait(lambda: not has("Builder:"), "Detailed evidence did not collapse")
        suite_receipt = directory / "format-comparison.json"
        press("Save comparison receipt…")
        dialog("Save comparison receipt", suite_receipt)
        wait(lambda: has("Comparison receipt saved.") and suite_receipt.is_file(), "Comparison receipt not created")
        wait(lambda: "Save comparison receipt…" in focused(), "Receipt dialog focus not restored")
        saved = json.loads(suite_receipt.read_text(encoding="utf-8"))
        assert saved["source_sha256"] == suite_hash and saved["source_unchanged"]
        assert saved["scratch_cleaned"] and saved["selected_records"] == 2
        assert len(saved["lanes"]) == 2 and all(lane["status"] == "valid" for lane in saved["lanes"])
        reads = [lane["read_median_seconds"] for lane in saved["lanes"]]
        assert all(t is not None and t > 0 for t in reads)
        ranking_labels = [n["name"] for n in nodes()
                          if re.fullmatch(r"Time vs fastest: (?:Fastest|[0-9]+\.[0-9]{2}×)", n["name"] or "")]
        expected_ranks = ["Time vs fastest: Fastest" if abs(t-min(reads)) <= 2.220446049250313e-16
                          else f"Time vs fastest: {t/min(reads):.2f}×" for t in reads]
        assert Counter(ranking_labels) == Counter(expected_ranks), "Displayed duration ratios do not match exact receipt"
        checks["format_suite_verified"] = True
        checks["format_suite_receipt"] = True
        focus_geometry_minheight = None
        for percent in (175, 150, 125, 100):
            press("Smaller text")
            wait(lambda: has(f"Text size {percent}%"), "Failed to restore default scale")
        navigate("Show comparison evidence")
        assert_format_summary_visible()
        assert_table_measurements_separate(2)
        screenshot("desktop-format-suite-summary-100.png")
        xdo("windowsize", main_window, 1380, 920)
        wait(lambda: window_size() == (1380, 920), "Wide comparison window not settled")
        navigate("Show comparison evidence")
        assert_format_summary_visible()
        assert_table_measurements_separate(2)
        screenshot("desktop-format-suite-wide.png")
        press("Dark appearance")
        wait(lambda: has("Light appearance"), "Compare dark appearance missing")
        navigate("Show comparison evidence")
        assert_format_summary_visible()
        assert_table_measurements_separate(2)
        screenshot("desktop-format-suite-wide-dark.png")
        xdo("windowsize", main_window, 760, 820)
        wait(lambda: window_size() == (760, 820), "Narrow comparison results not settled")
        navigate("Show comparison evidence")
        assert_format_summary_visible()
        screenshot("desktop-format-suite-narrow-dark.png")
        press("Light appearance")
        wait(lambda: has("Dark appearance"), "Compare light appearance not restored")
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size() == (1160, 820), "Default comparison window not restored")
        # Actual five-format authored corpus through the very same native UI,
        # exposing maximum comparison table width and all query lane columns.
        press("Change settings")
        wait(lambda: has("Start format benchmark") and has("format-suite.pgn"), "Change settings did not restore source and setup")
        for label in ("Compare SCID4", "Compare CBH (Brett)", "Compare 2CBH (Brett)"):
            press(label)
            wait(lambda label=label: selected_format(label), f"Missing selected format {label}")
        press("Start format benchmark")
        wait(lambda: all(has(name + " — Verified") for name in ("PGN", "PlyByte", "SCID4", "ChessBase CBH", "ChessBase 2CBH")), "Five strict format lanes not verified", 90)
        assert hashlib.sha256(suite_source.read_bytes()).hexdigest() == suite_hash
        assert not list(suite_scratch.iterdir())
        xdo("windowsize", main_window, 1380, 920)
        wait(lambda: window_size()==(1380,920), "Five-format wide result not settled")
        navigate("Show comparison evidence")
        assert_table_measurements_separate(5)
        screenshot("desktop-format-suite-five.png")
        # Real manual scrolling reveals the query result table, independently
        # timed and not ranked; this is visual evidence, not a fake mockup.
        xdo("mousemove", "--window", main_window, 800, 740)
        xdo("click", "--repeat", 5, 5)
        time.sleep(.35)
        screenshot("desktop-format-suite-five-queries.png")
        five_receipt = directory / "five-formats.json"
        press("Save comparison receipt…")
        dialog("Save comparison receipt", five_receipt)
        wait(lambda: has("Comparison receipt saved.") and five_receipt.is_file(), "Five-format receipt missing")
        five = json.loads(five_receipt.read_text(encoding="utf-8"))
        assert five["selected_records"] == 2 and five["source_sha256"] == suite_hash and five["source_unchanged"] and five["scratch_cleaned"]
        assert len(five["lanes"]) == 5 and all(lane["status"] == "valid" and lane["read_status"] == "valid" and lane["logical_sha256"] == five["canonical_sha256"] for lane in five["lanes"])
        checks["format_suite_five_verified"] = True
        xdo("windowsize", main_window, 1160, 820)
        wait(lambda: window_size()==(1160,820), "Default window not restored after five-format suite")
        press("Convert")
        wait(lambda: has("Start conversion") and has("cancel-source.pgn"), "Conversion workspace was not preserved")
        assert_selected_event("cancel-source.pgn", "Cancellation fixture",
                              "Result missing", 4, "?", "?")
        checks["format_suite_mode_preserved"] = True
        report["status"] = "passed"
except Exception as exc:
    report["error"] = str(exc)
    if proc and proc.poll() is None:
        try:
            report["accessible_nodes_at_failure"] = [{"role": n["role"], "name": n["name"], "text": n["text"], "enabled": n["enabled"], "sensitive": n["sensitive"], "checked": n["checked"], "pressed": n["pressed"], "selected": n["selected"], "focused": n["focused"], "focusable": n["focusable"]} for n in nodes()]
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
